use crate::common;
use common::*;
use ordust::config::{is_world_readable, validate_base_url, CliOverrides};
use ordust::{load_session_history_report, reconcile_stale_status, run_root_json};
use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

fn wait_until<F: FnMut() -> bool>(mut cond: F, timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cond(), "condition not reached in {:?}", timeout);
}

fn drain_events(rx: &std::sync::mpsc::Receiver<(String, EngineEvent)>) -> Vec<(String, EngineEvent)> {
    rx.try_iter().collect()
}

fn has_event(events: &[(String, EngineEvent)], pred: impl Fn(&EngineEvent) -> bool) -> bool {
    events.iter().any(|(_, e)| pred(e))
}

fn raw_reply(status: &str, extra_headers: &str, body: &str) -> Reply {
    Reply::Raw(format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        status, extra_headers, body.len(), body
    ))
}

fn sse_body(frames: &[String], done: bool) -> Reply {
    let body = if done { format!("{}data: [DONE]\n\n", frames.join("")) } else { frames.join("") };
    Reply::Raw(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    ))
}

#[test]
fn corrupt_state_is_quarantined_and_recovered() {
    let sb = sandbox("hard-corrupt-state");
    fs::write(sb.state.join("state.json"), "{not valid json").unwrap();
    let read = ordust::load_state(&sb.state).unwrap();
    assert!(read.agents.is_empty());
    assert!(sb.state.join("state.json").exists());
    let recovered = reconcile_stale_status(&sb.state).unwrap();
    assert!(recovered.agents.is_empty());
    assert!(!sb.state.join("state.json").exists());
    let quarantined: Vec<_> = fs::read_dir(&sb.state).unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.starts_with("state.json.corrupt."))
        .collect();
    assert_eq!(quarantined.len(), 1);
    assert!(ordust::load_state(&sb.state).unwrap().agents.is_empty());
}

#[test]
fn session_corrupt_lines_fall_back_to_last_valid_snapshot() {
    let sb = sandbox("hard-session-corrupt");
    let history = state_with(&sb.root, &sb.state);
    let path = sb.state.join("sessions/a1.jsonl");
    let snap1 = serde_json::to_string(&vec![msg("user", Some("first"))]).unwrap();
    let snap2 = serde_json::to_string(&vec![msg("user", Some("second")), msg("assistant", Some("reply"))]).unwrap();
    fs::write(&path, format!("{}\n{}\n{{\"truncated\":\n", snap1, snap2)).unwrap();
    let (loaded, warning) = load_session_history_report(&sb.state, "a1");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[1].content.as_deref(), Some("reply"));
    let warning = warning.expect("expected corrupt-line warning");
    assert!(warning.contains("corrupt line"), "{}", warning);
    assert_eq!(ordust::load_session_history(&sb.state, "a1").len(), 2);
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("AFTER CORRUPT", Some("stop"))])]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), history, sb.state.clone());
    assert!(engine.submit("a1", "continue").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Notice(n) if n.contains("corrupt line"))), "{:?}", events);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "AFTER CORRUPT")), "{:?}", events);
}

#[test]
fn empty_config_defaults_and_bad_url_and_pricing_fail_clearly() {
    let sb = sandbox("hard-config");
    let cfg = sb.root.join("config.json");
    fs::write(&cfg, "   \n").unwrap();
    let mut env = HashMap::new();
    env.insert("HOME".to_string(), sb.root.display().to_string());
    env.insert("ORDUST_CONFIG".to_string(), cfg.display().to_string());
    env.insert("OPENAI_API_KEY".to_string(), "k".to_string());
    env.insert("ORDUST_MODEL".to_string(), "m".to_string());
    let resolved = ordust::config::resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.base_url, ordust::DEFAULT_BASE_URL);
    for (body, needle) in [
        ("{bad", "cannot parse config file"),
        ("{\"base_url\":\"ftp://example.com\"}", "base_url"),
        ("{\"base_url\":\"http://\"}", "base_url"),
        ("{\"pricing\":{\"m\":{\"input_per_mtok\":-1}}}", "pricing"),
    ] {
        fs::write(&cfg, body).unwrap();
        let err = ordust::config::resolve(CliOverrides::default(), &env).err().expect("expected error");
        assert!(err.contains(needle), "body={} err={}", body, err);
    }
    assert!(validate_base_url("https://api.example.com/v1").is_ok());
    assert!(validate_base_url("http://127.0.0.1:8080").is_ok());
    assert!(validate_base_url("api.example.com").is_err());
    assert!(validate_base_url("https:///path").is_err());
    assert!(validate_base_url("https://a b.com").is_err());
}

#[test]
fn world_readable_config_is_detected() {
    use std::os::unix::fs::PermissionsExt;
    let sb = sandbox("hard-perms");
    let cfg = sb.root.join("config.json");
    fs::write(&cfg, "{}").unwrap();
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(is_world_readable(&cfg));
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!is_world_readable(&cfg));
    assert!(!is_world_readable(&sb.root.join("missing.json")));
}

#[test]
fn sse_malformed_chunks_and_missing_done_are_tolerated() {
    let sb = sandbox("hard-sse");
    let body = format!("data: {{not json}}\n\n{}", text_frame("good chunk", Some("stop")));
    let server = FakeServer::start(vec![sse_body(&[body], true)]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "good chunk")), "{:?}", events);
}

#[test]
fn sse_missing_done_accepts_stop_and_rejects_disconnect() {
    let sb = sandbox("hard-sse-done");
    let server = FakeServer::start(vec![
        sse_body(&[text_frame("no done marker", Some("stop"))], false),
        sse_body(&[text_frame("cut off", None)], false),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "first").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "no done marker")), "{:?}", events);
    assert!(engine.submit("a1", "second").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Error(err) if err.contains("truncated SSE"))), "{:?}", events);
}

#[test]
fn retry_after_header_overrides_backoff_on_429() {
    let sb = sandbox("hard-retry-after");
    let server = FakeServer::start(vec![
        raw_reply("429 Too Many Requests", "Retry-After: 0\r\n", "slow down"),
        Reply::sse(&[text_frame("recovered", Some("stop"))]),
    ]);
    let mut cfg = config(&server.url, 60_000);
    cfg.retry_base_ms = 5_000;
    cfg.max_retries = 1;
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    let started = Instant::now();
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(2), "Retry-After was not honored: {:?}", elapsed);
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "recovered")), "{:?}", events);
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn repeated_tool_calls_are_stopped_with_hint_and_clean_pairs() {
    let sb = sandbox("hard-loop");
    let call = || tool_frame(0, Some("t"), Some("read"), Some("{\"path\":\"/nonexistent-hardening\"}"), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call()]),
        Reply::sse(&[call()]),
        Reply::sse(&[call()]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Error(err) if err.contains("tool loop detected"))), "{:?}", events);
    assert_eq!(ordust::load_state(&sb.state).unwrap().agents[0].status, "error");
    let history = ordust::load_session_history(&sb.state, "a1");
    let vals: Vec<Value> = serde_json::to_value(&history).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
    assert!(history.iter().any(|m| m.role == "tool" && m.content.as_deref().unwrap_or("").contains("tool loop detected")));
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn cancel_all_stops_active_turn_and_chaos_does_not_deadlock() {
    let sb = sandbox("hard-cancel-all");
    let server = FakeServer::start(vec![
        Reply::Trickle(Duration::from_secs(2), vec![
            text_frame("streaming", None),
            text_frame(" more", Some("stop")),
        ]),
        Reply::sse(&[text_frame("ok1", Some("stop"))]),
        Reply::sse(&[text_frame("ok2", Some("stop"))]),
        Reply::sse(&[text_frame("ok3", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    let mut events = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        events.extend(rx.try_iter());
        if has_event(&events, |e| matches!(e, EngineEvent::TextDelta(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.cancel_all() >= 1);
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(3));
    assert_eq!(ordust::load_state(&sb.state).unwrap().agents[0].status, "idle");
    let mut threads = Vec::new();
    let engine = std::sync::Arc::new(engine);
    for _ in 0..3 {
        let eng = engine.clone();
        threads.push(std::thread::spawn(move || {
            for _ in 0..4 {
                let _ = eng.submit("a1", "burst");
                let _ = eng.cancel("a1");
            }
        }));
    }
    for t in threads {
        assert!(t.join().is_ok());
    }
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(8));
}

#[test]
fn run_json_returns_structured_result_and_hides_secrets() {
    let sb = sandbox("hard-json");
    let server = FakeServer::start(vec![Reply::sse(&[
        usage_frame(10, 5),
        text_frame("JSON OK", Some("stop")),
    ])]);
    let mut cfg = config(&server.url, 60_000);
    cfg.api_key = "sk-secret-json-key".into();
    let value = run_root_json(&cfg, "hello", "tester", &sb.state);
    assert_eq!(value["ok"], Value::Bool(true));
    assert_eq!(value["text"], Value::String("JSON OK".into()));
    assert_eq!(value["usage"]["prompt_tokens"].as_u64(), Some(10));
    assert_eq!(value["usage"]["completion_tokens"].as_u64(), Some(5));
    let blob = serde_json::to_string(&value).unwrap();
    assert!(!blob.contains("sk-secret-json-key"), "{}", blob);
    let state_raw = fs::read_to_string(sb.state.join("state.json")).unwrap();
    assert!(!state_raw.contains("sk-secret-json-key"));
    let session_raw = fs::read_to_string(sb.state.join("sessions").join(format!("{}.jsonl", value["agent_id"].as_str().unwrap()))).unwrap();
    assert!(!session_raw.contains("sk-secret-json-key"));
}

#[test]
fn cli_run_json_prints_json_on_success_and_failure() {
    let sb = sandbox("hard-cli-json");
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("CLI JSON OK", Some("stop"))]),
        raw_reply("500 Internal Server Error", "", "boom"),
    ]);
    let cfg_path = sb.root.join("config.json");
    let cfg_body = serde_json::json!({
        "base_url": server.url,
        "api_key": "sk-cli-secret-key",
        "model": "fake-model",
        "max_retries": 1,
        "retry_base_ms": 10
    });
    fs::write(&cfg_path, cfg_body.to_string()).unwrap();
    let bin = env!("CARGO_BIN_EXE_ordust");
    let run = |state: &str| -> (bool, Value, String) {
        let mut child = Command::new(bin)
            .args(["run", "--json", "--state-dir", &sb.state.join(state).display().to_string()])
            .env("ORDUST_CONFIG", &cfg_path)
            .env_remove("OPENAI_API_KEY")
            .env_remove("ORDUST_MODEL")
            .env_remove("OPENAI_BASE_URL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"say hi").unwrap();
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        let value: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        (out.status.success(), value, stderr)
    };
    let (ok, value, stderr) = run("ok-state");
    assert!(ok, "stderr={} value={}", stderr, value);
    assert_eq!(value["ok"], Value::Bool(true));
    assert_eq!(value["text"], Value::String("CLI JSON OK".into()));
    assert!(!stderr.contains("sk-cli-secret-key"));
    let (ok, value, stderr) = run("fail-state");
    assert!(!ok);
    assert_eq!(value["ok"], Value::Bool(false));
    assert!(value["error"].as_str().unwrap_or("").contains("500"));
    assert!(!stderr.contains("sk-cli-secret-key"));
}

#[test]
fn api_key_never_appears_in_events_or_export() {
    let sb = sandbox("hard-secrets");
    let server = FakeServer::start(vec![raw_reply("500 Internal Server Error", "", "explode")]);
    let mut cfg = config(&server.url, 60_000);
    cfg.api_key = "sk-top-secret-value".into();
    cfg.max_retries = 0;
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events = drain_events(&rx);
    let blob = format!("{:?}", events);
    assert!(!blob.contains("sk-top-secret-value"), "{}", blob);
    let export = engine.export_markdown("a1").unwrap();
    let content = fs::read_to_string(&export).unwrap();
    assert!(!content.contains("sk-top-secret-value"));
}
