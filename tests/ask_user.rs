use crate::common;
use common::*;
use ordust::{reconcile_stale_status, Engine, EngineEvent, State};
use std::thread;
use std::time::{Duration, Instant};

fn ask_frame(id: &str, question: &str) -> String {
    tool_frame(0, Some(id), Some("ask_user"), Some(&json!({"question": question}).to_string()), Some("tool_calls"))
}

fn ask_with_options_frame(id: &str, question: &str, options: &[&str]) -> String {
    tool_frame(0, Some(id), Some("ask_user"), Some(&json!({"question": question, "options": options}).to_string()), Some("tool_calls"))
}

fn ask_state(sb: &Sandbox) -> State {
    state_with(&sb.root, &sb.state)
}

fn wait_until<F: Fn() -> bool>(cond: F) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for condition");
}

#[test]
fn ask_user_persists_blocked_state_and_reply_resumes_turn() {
    let sb = sandbox("ask-block-reply");
    let server = FakeServer::start(vec![
        Reply::sse(&[ask_frame("c1", "Which port should I use?")]),
        Reply::sse(&[text_frame("Using port 8080", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), ask_state(&sb), sb.state.clone());
    assert!(engine.submit("a1", "set up server").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents.iter().any(|a| a.status == "blocked"));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].pending_question.as_deref(), Some("Which port should I use?"));
    assert!(engine.is_active("a1"));
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e, EngineEvent::ToolCall { name, .. } if name == "ask_user")));

    let tools = server.stream_requests()[0]["tools"].as_array().unwrap().clone();
    assert!(tools.iter().any(|t| t["function"]["name"] == "ask_user"
        && t["function"]["parameters"]["required"] == json!(["question"])));

    assert!(engine.reply("a1", "8080").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].status, "done");
    assert_eq!(saved.agents[0].pending_question, None);
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "ask_user" && result == "8080")), "{:?}", events);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let tool_msgs: Vec<&Value> = reqs[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool" && m["name"] == "ask_user").collect();
    assert_eq!(tool_msgs.len(), 1);
    assert_eq!(tool_msgs[0]["content"], "8080");
    let vals: Vec<Value> = reqs[1]["messages"].as_array().unwrap().iter().cloned().collect();
    assert_no_orphans(&vals);
}

#[test]
fn pause_blocked_ask_user_releases_wait() {
    let sb = sandbox("ask-pause-release");
    let server = FakeServer::start(vec![Reply::sse(&[ask_frame("c1", "Which port?")])]);
    let (engine, _rx) = Engine::new(config(&server.url, 60_000), ask_state(&sb), sb.state.clone());
    assert!(engine.submit("a1", "configure").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents.iter().any(|a| a.status == "blocked"));
    ordust::orchestration::runtime::set_pause_flag(&sb.state, "a1").unwrap();
    wait_until(|| !engine.is_active("a1"));
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "paused");
}

#[test]
fn ask_user_options_schema_and_persisted_pending_options() {
    let sb = sandbox("ask-options");
    let server = FakeServer::start(vec![
        Reply::sse(&[ask_with_options_frame("c1", "Which port should I use?", &["8080", "9090"])]),
        Reply::sse(&[text_frame("Using port 8080", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), ask_state(&sb), sb.state.clone());
    assert!(engine.submit("a1", "set up server").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents.iter().any(|a| a.status == "blocked"));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].pending_question.as_deref(), Some("Which port should I use?"));
    assert_eq!(saved.agents[0].pending_options, vec!["8080", "9090"]);

    let tools = server.stream_requests()[0]["tools"].as_array().unwrap().clone();
    let schema = tools.iter().find(|t| t["function"]["name"] == "ask_user").unwrap()["function"]["parameters"].clone();
    assert_eq!(schema["required"], json!(["question"]));
    assert_eq!(schema["properties"]["options"]["type"], json!("array"));
    assert_eq!(schema["properties"]["options"]["items"]["type"], json!("string"));

    assert!(engine.reply("a1", "8080").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].status, "done");
    assert_eq!(saved.agents[0].pending_question, None);
    assert!(saved.agents[0].pending_options.is_empty());
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "ask_user" && result == "8080")));
}

#[test]
fn submit_to_blocked_agent_routes_reply_instead_of_queueing() {
    let sb = sandbox("ask-submit-reply");
    let server = FakeServer::start(vec![
        Reply::sse(&[ask_frame("c1", "Proceed?")]),
        Reply::sse(&[text_frame("Proceeding", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), ask_state(&sb), sb.state.clone());
    assert!(engine.submit("a1", "start").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents.iter().any(|a| a.status == "blocked"));
    assert!(engine.submit("a1", "yes, proceed").unwrap());
    wait_until(|| !engine.is_active("a1"));
    assert!(engine.queued_counts().is_empty());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "done");
    assert_eq!(engine.reply("a1", "late"), Err("agent a1 is not waiting for a reply".into()));
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "ask_user" && result == "yes, proceed")));
}

#[test]
fn headless_ask_user_prints_question_and_returns_tool_error() {
    let sb = sandbox("ask-headless");
    let server = FakeServer::start(vec![
        Reply::sse(&[ask_frame("c1", "Pick a branch name?")]),
        Reply::sse(&[text_frame("FALLBACK", Some("stop"))]),
    ]);
    let (ok, out, err) = run_cli(&server.url, &[], "start");
    assert!(ok, "stderr: {}", err);
    assert_eq!(out, "FALLBACK");
    assert!(err.contains("Pick a branch name?"), "{}", err);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let tool_msgs: Vec<&Value> = reqs[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool" && m["name"] == "ask_user").collect();
    assert_eq!(tool_msgs.len(), 1);
    assert!(tool_msgs[0]["content"].as_str().unwrap().contains("no interactive user (headless)"));
    let vals: Vec<Value> = reqs[1]["messages"].as_array().unwrap().iter().cloned().collect();
    assert_no_orphans(&vals);
    drop(sb);
}

#[test]
fn reconcile_clears_blocked_pending_and_repairs_orphan_ask_call() {
    let sb = sandbox("ask-reconcile");
    let mut state = ask_state(&sb);
    state.agents[0].status = "blocked".into();
    state.agents[0].pending_question = Some("Continue?".into());
    save_state(&sb.state, &state).unwrap();
    let history = vec![
        msg("user", Some("do the thing")),
        Message {
            role: "assistant".into(),
            content: None,
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall {
                    name: "ask_user".into(),
                    arguments: "{\"question\":\"Continue?\"}".into(),
                },
            }]),
            tool_call_id: None,
            name: None,
            reasoning: None, images: None,
        },
    ];
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&history).unwrap() + "\n").unwrap();

    let reconciled = reconcile_stale_status(&sb.state).unwrap();
    assert_eq!(reconciled.agents[0].status, "idle");
    assert_eq!(reconciled.agents[0].pending_question, None);
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].status, "idle");
    assert_eq!(saved.agents[0].pending_question, None);
    let repaired = load_session_history(&sb.state, "a1");
    assert_eq!(repaired.len(), 3);
    assert_eq!(repaired[2].role, "tool");
    assert_eq!(repaired[2].tool_call_id.as_deref(), Some("c1"));
    assert_eq!(repaired[2].name.as_deref(), Some("ask_user"));
    assert_eq!(repaired[2].content.as_deref(), Some("user did not reply (interrupted)"));
    let vals: Vec<Value> = serde_json::to_value(&repaired).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
}
