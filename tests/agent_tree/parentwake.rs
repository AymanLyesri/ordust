use crate::common::{self, config, sandbox, state_with, text_frame, FakeServer, Reply};
use ordust::Engine;
use std::fs;
use std::time::{Duration, Instant};

fn wait_active(engine: &Engine, id: &str, want: bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.is_active(id) != want && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(engine.is_active(id), want, "active state for {}", id);
}

fn child_state(sb: &crate::common::Sandbox, status: &str) -> ordust::State {
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "done".into();
    let mut child = common::agent("a2", "worker-test", &sb.root, &sb.state);
    child.parent_id = Some("a1".into());
    child.status = status.into();
    child.parent_notified = false;
    state.agents.push(child);
    state
}

fn write_session(path: &str, messages: &[ordust::Message]) {
    fs::write(path, serde_json::to_string(messages).unwrap() + "\n").unwrap();
}

#[test]
fn finished_child_delivers_final_text_to_parent_once() {
    let sb = sandbox("pw-deliver-once");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("PARENT_ACK", Some("stop"))])]);
    let state = child_state(&sb, "done");
    write_session(&state.agents[1].session_file, &[
        common::msg("user", Some("do task")),
        common::msg("assistant", Some("CHILD_FINAL_42")),
    ]);
    let mut raw = serde_json::to_value(&state).unwrap();
    raw["agents"][1].as_object_mut().unwrap().remove("parent_notified");
    fs::write(sb.state.join("state.json"), serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let loaded = ordust::load_state(&sb.state).unwrap();
    assert!(!loaded.agents[1].parent_notified);
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), loaded, sb.state.clone());
    assert_eq!(eng.deliver_finished_children(), 1);
    wait_active(&eng, "a1", true);
    wait_active(&eng, "a1", false);
    let reqs = srv.stream_requests();
    assert_eq!(reqs.len(), 1);
    let prompt = reqs[0]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
    assert!(prompt.contains("worker-test") && prompt.contains("done") && prompt.contains("CHILD_FINAL_42"), "{}", prompt);
    let disk = ordust::load_state(&sb.state).unwrap();
    assert!(disk.agents.iter().find(|a| a.id == "a2").unwrap().parent_notified);
    assert_eq!(eng.deliver_finished_children(), 0);
    assert_eq!(srv.stream_requests().len(), 1);
    let parent_history = ordust::load_session_history(&sb.state, "a1");
    assert!(parent_history.iter().any(|m| m.content.as_deref().unwrap_or("").contains("CHILD_FINAL_42")), "{:?}", parent_history);
}

#[test]
fn delivery_to_active_local_parent_queues_once() {
    let sb = sandbox("pw-deliver-queue");
    let srv = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(300), common::http_response("200 OK", &common::sse_response(&[text_frame("FIRST", Some("stop"))]))),
        Reply::sse(&[text_frame("SECOND", Some("stop"))]),
    ]);
    let mut state = child_state(&sb, "done");
    state.agents[0].status = "idle".into();
    write_session(&state.agents[1].session_file, &[common::msg("assistant", Some("QUEUED_CHILD_RESULT"))]);
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), state, sb.state.clone());
    eng.submit("a1", "first prompt").unwrap();
    wait_active(&eng, "a1", true);
    assert_eq!(eng.deliver_finished_children(), 1);
    assert_eq!(eng.deliver_finished_children(), 0);
    assert_eq!(eng.queued_prompts().get("a1").unwrap().len(), 1);
    assert!(eng.queued_prompts().get("a1").unwrap()[0].contains("QUEUED_CHILD_RESULT"));
    wait_active(&eng, "a1", false);
    let reqs = srv.stream_requests();
    assert_eq!(reqs.len(), 2);
    let second = reqs[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
    assert!(second.contains("QUEUED_CHILD_RESULT"), "{}", second);
    assert!(ordust::load_state(&sb.state).unwrap().agents[1].parent_notified);
}

#[test]
fn delivery_defers_for_blocked_and_external_working_parents() {
    let sb = sandbox("pw-deliver-defer");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("UNBLOCKED", Some("stop"))])]);
    let mut state = child_state(&sb, "done");
    state.agents[0].status = "blocked".into();
    state.agents[0].pending_question = Some("Which branch?".into());
    write_session(&state.agents[1].session_file, &[common::msg("assistant", Some("WORKER_DONE"))]);
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), state, sb.state.clone());
    assert_eq!(eng.deliver_finished_children(), 0);
    assert!(!eng.rt.state.lock().unwrap().agents[1].parent_notified);
    assert!(srv.stream_requests().is_empty());
    {
        let mut guard = eng.rt.state.lock().unwrap();
        guard.agents[0].status = "working".into();
        guard.agents[0].pending_question = None;
    }
    assert_eq!(eng.deliver_finished_children(), 0);
    assert!(srv.stream_requests().is_empty());
    {
        let mut guard = eng.rt.state.lock().unwrap();
        guard.agents[0].status = "done".into();
    }
    assert_eq!(eng.deliver_finished_children(), 1);
    wait_active(&eng, "a1", true);
    wait_active(&eng, "a1", false);
    assert_eq!(srv.stream_requests().len(), 1);
    assert!(srv.stream_requests()[0]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str().unwrap().contains("WORKER_DONE"));
}

#[test]
fn tool_spawn_agent_child_is_marked_notified_and_not_delivered_twice() {
    use crate::common::tool_frame;

    let sb = sandbox("pw-sync-spawn");
    let args = serde_json::json!({"name": "sync-child", "prompt": "do work"}).to_string();
    let srv = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("spawn_agent"), Some(&args), Some("tool_calls"))]),
        Reply::sse(&[text_frame("SYNC_CHILD_TEXT", Some("stop"))]),
        Reply::sse(&[text_frame("PARENT_SUMMARY", Some("stop"))]),
    ]);
    let state = state_with(&sb.root, &sb.state);
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), state, sb.state.clone());
    eng.submit("a1", "spawn a child").unwrap();
    wait_active(&eng, "a1", true);
    wait_active(&eng, "a1", false);
    let disk = ordust::load_state(&sb.state).unwrap();
    let child = disk.agents.iter().find(|a| a.name == "sync-child").unwrap();
    assert_eq!(child.status, "done");
    assert!(child.parent_notified);
    assert_eq!(eng.deliver_finished_children(), 0);
    assert_eq!(srv.stream_requests().len(), 3);
    let history = ordust::load_session_history(&sb.state, "a1");
    assert!(history.iter().any(|m| m.role == "tool" && m.content.as_deref().unwrap_or("").contains("SYNC_CHILD_TEXT")));
}

#[test]
fn legacy_tool_spawned_child_without_flag_is_not_redelivered() {

    let sb = sandbox("pw-legacy-sync");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("PARENT_NO_DUP", Some("stop"))])]);
    let mut state = child_state(&sb, "done");
    state.agents[1].name = "sync-child".into();
    let args = serde_json::json!({"name": "sync-child", "prompt": "do work"}).to_string();
    write_session(&state.agents[0].session_file, &[
        common::msg("user", Some("spawn")),
        ordust::Message { tool_calls: Some(vec![ordust::ToolCall {
            id: "c1".into(),
            kind: "function".into(),
            function: ordust::FunctionCall { name: "spawn_agent".into(), arguments: args },
        }]), ..common::msg("assistant", None) },
        ordust::Message { name: Some("spawn_agent".into()), tool_call_id: Some("c1".into()), ..common::msg("tool", Some("LEGACY_CHILD_TEXT")) },
    ]);
    write_session(&state.agents[1].session_file, &[common::msg("assistant", Some("LEGACY_CHILD_TEXT"))]);
    let mut raw = serde_json::to_value(&state).unwrap();
    raw["agents"][1].as_object_mut().unwrap().remove("parent_notified");
    fs::write(sb.state.join("state.json"), serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), ordust::load_state(&sb.state).unwrap(), sb.state.clone());
    assert_eq!(eng.deliver_finished_children(), 0);
    assert!(ordust::load_state(&sb.state).unwrap().agents[1].parent_notified);
    assert!(srv.stream_requests().is_empty());
}

#[test]
fn error_child_delivers_failure_status_with_placeholder() {
    let sb = sandbox("pw-error-child");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("ACK", Some("stop"))])]);
    let state = child_state(&sb, "error");
    let (eng, _rx) = Engine::new(config(&srv.url, 20000), state, sb.state.clone());
    assert_eq!(eng.deliver_finished_children(), 1);
    wait_active(&eng, "a1", true);
    wait_active(&eng, "a1", false);
    let reqs = srv.stream_requests();
    let prompt = reqs[0]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
    assert!(prompt.contains("error") && prompt.contains("worker-test"), "{}", prompt);
}
