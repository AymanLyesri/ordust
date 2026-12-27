use crate::common;
use common::*;

#[test]
fn multiple_tool_calls_execute_in_order() {
    let sb = sandbox("multi-tool");
    let f1 = sb.root.join("one.txt");
    let f2 = sb.root.join("two.txt");
    let a1 = json!({"path": f1.display().to_string(), "content": "FIRST"}).to_string();
    let a2 = json!({"path": f2.display().to_string(), "content": "SECOND"}).to_string();
    let server = FakeServer::start(vec![
        Reply::sse(&[
            tool_frame(0, Some("c1"), Some("write"), Some(&a1), None),
            tool_frame(1, Some("c2"), Some("write"), Some(&a2), Some("tool_calls")),
        ]),
        Reply::sse(&[text_frame("both written", Some("stop"))]),
    ]);
    let rt = runtime(&server.url, state_with(&sb.root, &sb.state), &sb.state, 60_000);
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    assert_eq!(run_agent_turn(&rt, &a, "write two files", &mut sink).unwrap(), "both written");
    assert_eq!(fs::read_to_string(&f1).unwrap(), "FIRST");
    assert_eq!(fs::read_to_string(&f2).unwrap(), "SECOND");
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let first_tools = reqs[0]["tools"].as_array().unwrap();
    let names: Vec<&str> = first_tools.iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"grep") && names.contains(&"glob"), "{:?}", names);
    let calls = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "assistant" && !m["tool_calls"].is_null()).unwrap()["tool_calls"].as_array().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["id"], "c1");
    assert_eq!(calls[1]["id"], "c2");
    let results: Vec<&Value> = reqs[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool").collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["tool_call_id"], "c1");
    assert_eq!(results[1]["tool_call_id"], "c2");
    assert!(results[0]["content"].as_str().unwrap().contains("one.txt"), "{:?}", results);
    assert!(results[1]["content"].as_str().unwrap().contains("two.txt"), "{:?}", results);
    let calls_seen: Vec<String> = sink.0.iter().filter_map(|e| match e {
        EngineEvent::ToolCall { name, .. } => Some(name.clone()),
        _ => None,
    }).collect();
    assert_eq!(calls_seen, vec!["write", "write"]);
}

#[test]
fn malformed_tool_arguments_return_error_and_loop_continues() {
    let sb = sandbox("malformed-args");
    let server = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("write"), Some("{broken json"), Some("tool_calls"))]),
        Reply::sse(&[text_frame("recovered", Some("stop"))]),
    ]);
    let rt = runtime(&server.url, state_with(&sb.root, &sb.state), &sb.state, 60_000);
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    assert_eq!(run_agent_turn(&rt, &a, "try a bad call", &mut sink).unwrap(), "recovered");
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let msgs = reqs[1]["messages"].as_array().unwrap();
    assert_no_orphans(msgs);
    let tool = msgs.iter().find(|m| m["role"] == "tool").unwrap();
    assert!(tool["content"].as_str().unwrap().contains("error"), "{}", tool);
    assert!(sink.0.iter().any(|e| matches!(e, EngineEvent::ToolResult { result, .. } if result.contains("error"))));
}

#[test]
fn retries_recover_on_500_and_429_with_backoff() {
    let server = FakeServer::start(vec![
        Reply::status("500 Internal Server Error", "server exploded"),
        Reply::status("429 Too Many Requests", "slow down"),
        Reply::sse(&[text_frame("ok after retries", Some("stop"))]),
    ]);
    let args = ["--max-retries", "3", "--retry-base-ms", "120"];
    let start = Instant::now();
    let (ok, stdout, stderr) = run_cli(&server.url, &args, "hello\n");
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "ok after retries");
    assert_eq!(server.stream_requests().len(), 3);
    assert!(start.elapsed() >= Duration::from_millis(350), "no backoff observed");
}

#[test]
fn retries_exhausted_report_clear_error() {
    let server = FakeServer::start(vec![
        Reply::status("503 Service Unavailable", "down one"),
        Reply::status("503 Service Unavailable", "down two"),
        Reply::status("503 Service Unavailable", "down three"),
    ]);
    let (ok, _, stderr) = run_cli(&server.url, &["--max-retries", "2", "--retry-base-ms", "10"], "hello\n");
    assert!(!ok, "expected failure after retries");
    assert!(stderr.contains("503") && stderr.contains("down three") && stderr.contains("retries"), "{}", stderr);
    assert_eq!(server.stream_requests().len(), 3);
}

#[test]
fn request_timeout_stops_slow_server() {
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(1500), sse_response(&[text_frame("too late", Some("stop"))])),
        Reply::Delay(Duration::from_millis(1500), sse_response(&[text_frame("too late", Some("stop"))])),
    ]);
    let (ok, _, stderr) = run_cli(&server.url, &["--max-retries", "1", "--retry-base-ms", "10", "--request-timeout-s", "1"], "hello\n");
    assert!(!ok, "expected timeout error");
    assert!(stderr.contains("timed out") || stderr.contains("timeout") || stderr.contains("request failed"), "{}", stderr);
    assert_eq!(server.stream_requests().len(), 2);
}

