use crate::common;
use common::*;
use ordust::{load_session_history, load_state, save_state, Engine, EngineEvent};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

fn wait_until<F: FnMut() -> bool>(mut cond: F, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for condition");
}

fn drain_events(rx: &std::sync::mpsc::Receiver<(String, EngineEvent)>) -> Vec<(String, EngineEvent)> {
    rx.try_iter().collect()
}

fn has_event(events: &[(String, EngineEvent)], pred: impl Fn(&EngineEvent) -> bool) -> bool {
    events.iter().any(|(_, e)| pred(e))
}

fn assert_no_sleep_procs(marker: &str) {
    let out = Command::new("ps").args(["-eo", "args"]).output().unwrap();
    let ps = String::from_utf8_lossy(&out.stdout);
    for line in ps.lines() {
        assert!(!line.contains(marker), "leaked process: {}", line);
    }
}

fn bash_frame(id: &str, command: &str) -> String {
    tool_frame(0, Some(id), Some("bash"), Some(&json!({"command": command, "timeout_s": 60}).to_string()), Some("tool_calls"))
}

fn ask_frame(id: &str, question: &str) -> String {
    tool_frame(0, Some(id), Some("ask_user"), Some(&json!({"question": question}).to_string()), Some("tool_calls"))
}

#[test]
fn cancel_mid_stream_aborts_fast_sets_idle_and_next_turn_works() {
    let sb = sandbox("cancel-stream");
    let server = FakeServer::start(vec![
        Reply::Trickle(Duration::from_secs(3), vec![
            text_frame("part one", None),
            text_frame(" part two", Some("stop")),
        ]),
        Reply::sse(&[text_frame("SECOND TURN OK", Some("stop"))]),
        Reply::sse(&[text_frame("AFTER CANCEL", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    let start = Instant::now();
    assert!(engine.submit("a1", "first prompt").unwrap());
    assert!(!engine.submit("a1", "queued prompt").unwrap());
    let mut events = Vec::new();
    wait_until(|| {
        events.extend(rx.try_iter());
        has_event(&events, |e| matches!(e, EngineEvent::TextDelta(t) if t == "part one"))
    }, Duration::from_secs(5));
    assert_eq!(engine.queued_counts().get("a1").copied(), Some(1));
    assert!(engine.cancel("a1").unwrap());
    wait_until(|| {
        events.extend(rx.try_iter());
        has_event(&events, |e| *e == EngineEvent::Error("cancelled by user".into()))
    }, Duration::from_secs(2));
    assert!(start.elapsed() < Duration::from_secs(2), "cancel took {:?}", start.elapsed());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "done" && !engine.is_active("a1"), Duration::from_secs(10));
    events.extend(rx.try_iter());
    assert!(has_event(&events, |e| matches!(e, EngineEvent::TextDelta(t) if t.contains("SECOND TURN OK"))), "{:?}", events);
    assert_eq!(server.stream_requests().len(), 2);
    let history = load_session_history(&sb.state, "a1");
    let vals: Vec<Value> = serde_json::to_value(&history).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);

    let saved = load_state(&sb.state).unwrap();
    let (engine2, rx2) = Engine::new(config(&server.url, 60_000), saved, sb.state.clone());
    assert!(engine2.submit("a1", "after cancel").unwrap());
    wait_until(|| !engine2.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = drain_events(&rx2);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::TextDelta(t) if t.contains("AFTER CANCEL"))), "{:?}", events);
}

#[test]
fn cancel_idle_and_status_events_are_visible() {
    let sb = sandbox("cancel-idle");
    let server = FakeServer::start(vec![
        Reply::Trickle(Duration::from_secs(3), vec![
            text_frame("streaming", None),
            text_frame(" more", Some("stop")),
        ]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(!engine.cancel("a1").unwrap());
    assert_eq!(engine.cancel("missing"), Err("unknown agent missing".into()));
    assert!(engine.submit("a1", "go").unwrap());
    let mut events = Vec::new();
    wait_until(|| {
        events.extend(rx.try_iter());
        has_event(&events, |e| matches!(e, EngineEvent::TextDelta(_)))
    }, Duration::from_secs(5));
    assert!(engine.cancel("a1").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    events.extend(rx.try_iter());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "idle");
    let events: Vec<_> = events;
    assert!(has_event(&events, |e| *e == EngineEvent::Error("cancelled by user".into())), "{:?}", events);
    assert!(has_event(&events, |e| *e == EngineEvent::Status("idle".into())), "{:?}", events);
    assert!(!has_event(&events, |e| matches!(e, EngineEvent::Done(_))), "{:?}", events);
}

#[test]
fn cancel_bash_kills_process_group_and_records_cancelled_tool_result() {
    let sb = sandbox("cancel-bash");
    let marker = format!("ordust-kill-marker-{}", std::process::id());
    let command = format!("touch {}/started; sleep 30 # {}", sb.root.display(), marker);
    let server = FakeServer::start(vec![Reply::sse(&[bash_frame("b1", &command)])]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    let start = Instant::now();
    assert!(engine.submit("a1", "sleep").unwrap());
    wait_until(|| sb.root.join("started").exists(), Duration::from_secs(5));
    assert!(engine.cancel("a1").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    assert!(start.elapsed() < Duration::from_secs(5), "bash cancel took {:?}", start.elapsed());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "idle");
    let events: Vec<_> = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::ToolResult { name, result } if name == "bash" && result.contains("cancelled"))), "{:?}", events);
    assert!(has_event(&events, |e| *e == EngineEvent::Error("cancelled by user".into())), "{:?}", events);
    let history = load_session_history(&sb.state, "a1");
    let tool_msg = history.iter().find(|m| m.role == "tool").unwrap();
    assert!(tool_msg.content.as_deref().unwrap().contains("cancelled"));
    let vals: Vec<Value> = serde_json::to_value(&history).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
    assert_no_sleep_procs(&marker);
}

#[test]
fn cancel_blocked_ask_user_releases_wait_without_orphan() {
    let sb = sandbox("cancel-ask");
    let server = FakeServer::start(vec![Reply::sse(&[ask_frame("q1", "Which port?")])]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "configure").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents.iter().any(|a| a.status == "blocked"), Duration::from_secs(5));
    assert!(engine.cancel("a1").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].status, "idle");
    assert_eq!(saved.agents[0].pending_question, None);
    assert_eq!(engine.reply("a1", "8080"), Err("agent a1 is not waiting for a reply".into()));
    let events: Vec<_> = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::ToolResult { name, result } if name == "ask_user" && result.contains("cancelled"))), "{:?}", events);
    assert!(has_event(&events, |e| *e == EngineEvent::Error("cancelled by user".into())), "{:?}", events);
    let history = load_session_history(&sb.state, "a1");
    let vals: Vec<Value> = serde_json::to_value(&history).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
}

#[test]
fn remove_agent_cancels_and_deletes_descendants() {
    let sb = sandbox("remove-tree");
    let marker = format!("ordust-remove-marker-{}", std::process::id());
    let mut state = state_with(&sb.root, &sb.state);
    let mut child = common::agent("a2", "child", &sb.root, &sb.state);
    child.parent_id = Some("a1".into());
    let mut grandchild = common::agent("a3", "grandchild", &sb.root, &sb.state);
    grandchild.parent_id = Some("a2".into());
    state.agents.extend([child, grandchild]);
    save_state(&sb.state, &state).unwrap();

    let command = format!("sleep 30 # {}", marker);
    let server = FakeServer::start(vec![
        Reply::sse(&[bash_frame("b2", &command)]),
        Reply::sse(&[bash_frame("b3", &command)]),
        Reply::sse(&[bash_frame("b1", &command)]),
    ]);
    let (engine, _rx) = Engine::new(config(&server.url, 60_000), state, sb.state.clone());
    assert!(engine.submit("a2", "child sleeps").unwrap());
    assert!(engine.submit("a3", "grandchild sleeps").unwrap());
    wait_until(|| engine.is_active("a2") && engine.is_active("a3"), Duration::from_secs(5));
    assert_eq!(engine.remove("missing"), Err("unknown agent missing".into()));
    engine.remove("a1").unwrap();
    wait_until(|| load_state(&sb.state).unwrap().agents.is_empty(), Duration::from_secs(5));
    assert!(!engine.is_active("a2") && !engine.is_active("a3"), "a2={} a3={} rt={:?} state={:?}",
        engine.is_active("a2"), engine.is_active("a3"),
        engine.rt.active.lock().unwrap(), load_state(&sb.state).unwrap().agents.len());
    assert!(engine.submit("a2", "gone").is_err());
    assert_no_sleep_procs(&marker);
}
