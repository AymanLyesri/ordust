use crate::common;
use common::*;
use ordust::EngineEvent;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::mpsc;
use std::thread;

fn wait_until<F: Fn() -> bool>(cond: F) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for condition");
}

fn drain_events(rx: &mpsc::Receiver<(String, EngineEvent)>) -> Vec<EngineEvent> {
    let mut out = Vec::new();
    while let Ok((_, e)) = rx.try_recv() {
        out.push(e);
    }
    out
}

fn snapshot_lines(state_dir: &std::path::Path, agent_id: &str) -> Vec<Value> {
    let path = state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
    let file = fs::File::open(path).unwrap();
    let mut last: Option<Vec<Value>> = None;
    for line in BufReader::new(file).lines() {
        let line = line.unwrap();
        if let Ok(Value::Array(messages)) = serde_json::from_str::<Value>(&line) {
            last = Some(messages);
        }
    }
    last.unwrap_or_default()
}

fn sse(frames: &[String]) -> String {
    sse_response(frames)
}

fn user_contents(req: &Value) -> Vec<String> {
    req["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap_or("").to_string())
        .collect()
}

fn roles(req: &Value) -> Vec<String> {
    req["messages"].as_array().unwrap().iter()
        .map(|m| m["role"].as_str().unwrap_or("").to_string())
        .collect()
}

fn event_text(events: &[EngineEvent], prefix: &str) -> Vec<String> {
    events.iter().filter_map(|e| match e {
        EngineEvent::UserPrompt(t) if prefix == "UserPrompt" => Some(t.clone()),
        EngineEvent::Done(t) if prefix == "Done" => Some(t.clone()),
        _ => None,
    }).collect()
}

#[test]
fn queued_prompt_redirects_after_no_tool_response_in_same_turn() {
    let sb = sandbox("queue-redirect-notool");
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(400), sse(&[text_frame("RESP_A", Some("stop"))])),
        Reply::sse(&[text_frame("FINAL", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "first").unwrap());
    wait_until(|| server.requests().len() == 1);
    assert!(!engine.submit("a1", "queued").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let events = drain_events(&rx);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(user_contents(&reqs[0]), vec!["first"]);
    assert_eq!(user_contents(&reqs[1]), vec!["first", "queued"]);
    assert_eq!(event_text(&events, "UserPrompt"), vec!["first", "queued"]);
    assert_eq!(event_text(&events, "Done"), vec!["FINAL"]);
    let history = snapshot_lines(&sb.state, "a1");
    let idx = history.iter().position(|m| m["role"] == "assistant" && m["content"] == "RESP_A").unwrap();
    assert_eq!(history[idx + 1]["role"], "user");
    assert_eq!(history[idx + 1]["content"], "queued");
    assert_eq!(history.last().unwrap()["content"], "FINAL");
}

#[test]
fn queued_prompt_redirects_after_tool_batch_before_next_request() {
    let sb = sandbox("queue-redirect-tools");
    let args = json!({"command": "echo hi"}).to_string();
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(400), sse(&[tool_frame(0, Some("c1"), Some("bash"), Some(&args), Some("tool_calls"))])),
        Reply::sse(&[text_frame("FINAL", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "first").unwrap());
    wait_until(|| server.requests().len() == 1);
    assert!(!engine.submit("a1", "queued").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let events = drain_events(&rx);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let r = roles(&reqs[1]);
    assert_eq!(&r[r.len() - 3..], &["assistant", "tool", "user"]);
    let msgs = reqs[1]["messages"].as_array().unwrap();
    let tool = &msgs[msgs.len() - 2];
    assert_eq!(tool["role"], "tool");
    assert!(tool["content"].as_str().unwrap_or("").contains("hi"));
    assert_eq!(reqs[1]["messages"].as_array().unwrap().last().unwrap()["content"], "queued");
    assert_eq!(event_text(&events, "UserPrompt"), vec!["first", "queued"]);
    assert_eq!(event_text(&events, "Done"), vec!["FINAL"]);
    let history = snapshot_lines(&sb.state, "a1");
    let idx = history.iter().position(|m| m["role"] == "tool").unwrap();
    assert_eq!(history[idx + 1]["role"], "user");
    assert_eq!(history[idx + 1]["content"], "queued");
}

#[test]
fn queued_prompts_redirect_one_per_boundary_in_fifo_order() {
    let sb = sandbox("queue-redirect-fifo");
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(400), sse(&[text_frame("R1", Some("stop"))])),
        Reply::Delay(Duration::from_millis(300), sse(&[text_frame("R2", Some("stop"))])),
        Reply::sse(&[text_frame("R3", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "first").unwrap());
    wait_until(|| server.requests().len() == 1);
    assert!(!engine.submit("a1", "q1").unwrap());
    assert!(!engine.submit("a1", "q2").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let events = drain_events(&rx);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(user_contents(&reqs[0]), vec!["first"]);
    assert_eq!(user_contents(&reqs[1]), vec!["first", "q1"]);
    assert_eq!(user_contents(&reqs[2]), vec!["first", "q1", "q2"]);
    assert_eq!(event_text(&events, "UserPrompt"), vec!["first", "q1", "q2"]);
    assert_eq!(event_text(&events, "Done"), vec!["R3"]);
}
