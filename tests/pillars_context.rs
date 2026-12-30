use crate::common;
use common::*;
use ordust::{load_session_history, load_state};

#[test]
fn compaction_summarizes_without_orphans_and_persists_snapshot() {
    let sb = sandbox("compaction");
    let sp = sb.root.join("system.txt");
    fs::write(&sp, "SYSTEM_MARKER").unwrap();
    let mut replies = Vec::new();
    for i in 0..6 {
        let args = json!({"command": format!("echo MARKER{}_{}", i, "x".repeat(80))}).to_string();
        replies.push(Reply::sse(&[tool_frame(0, Some(&format!("call_{}", i)), Some("bash"), Some(&args), Some("tool_calls"))]));
    }
    replies.push(Reply::sse(&[text_frame("finished", Some("stop"))]));
    let server = FakeServer::start(replies);
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .env_remove("ORDUST_CONFIG")
        .env("OPENAI_BASE_URL", &server.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", &sb.state)
        .args(["--context-cap", "60", "--system-prompt-file", sp.to_str().unwrap(), "--retry-base-ms", "10"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "finished");
    let stream_reqs = server.stream_requests();
    let summary_reqs = server.summary_requests();
    assert_eq!(stream_reqs.len(), 7);
    assert!(!summary_reqs.is_empty(), "expected non-streaming summary call");
    assert_eq!(summary_reqs[0]["stream"], false);
    assert_eq!(summary_reqs[0]["model"], "deepseek-v4.1-flash");
    let last = stream_reqs.last().unwrap()["messages"].as_array().unwrap();
    assert_eq!(last[0]["role"], "system");
    let sys = last[0]["content"].as_str().unwrap();
    assert!(sys.starts_with("## Environment\n"), "{}", &sys[..sys.len().min(120)]);
    assert!(sys.find("SYSTEM_MARKER").unwrap() > sys.find("source: assets/SYSTEM.md").unwrap());
    assert!(sys.find("## Tool use policy").unwrap() < sys.find("## Orchestration").unwrap());
    assert!(last.iter().any(|m| m["content"].as_str().unwrap_or("").contains("SUMMARY_MARKER")), "{:?}", last);
    assert!(!last.iter().any(|m| m["content"].as_str().unwrap_or("").contains("MARKER0")), "oldest turn not compacted");
    assert!(last.iter().any(|m| m["content"].as_str().unwrap_or("").contains("MARKER5")), "newest turn missing");
    for req in server.requests() {
        assert_no_orphans(req["messages"].as_array().unwrap());
    }
    let state = load_state(&sb.state).unwrap();
    let root = state.agents.iter().find(|a| a.parent_id.is_none()).unwrap();
    let session = load_session_history(&sb.state, &root.id);
    assert!(!session.is_empty());
    let snapshot = serde_json::to_value(&session).unwrap();
    assert_no_orphans(snapshot.as_array().unwrap());
    assert!(serde_json::to_string(&snapshot).unwrap().contains("SUMMARY_MARKER"));
}

#[test]
fn usage_from_provider_and_estimate_recorded_on_agent() {
    let sb = sandbox("usage-provided");
    let server = FakeServer::start(vec![Reply::sse(&[
        usage_frame(17, 9),
        text_frame("hello", Some("stop")),
    ])]);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&config(&server.url, 60_000), "hi", "root", &sb.state, &mut out, &mut err).unwrap();
    let state = load_state(&sb.state).unwrap();
    let root = state.agents.last().unwrap();
    assert_eq!(root.prompt_tokens, 17);
    assert_eq!(root.completion_tokens, 9);
    let raw = fs::read_to_string(sb.state.join("state.json")).unwrap();
    assert!(raw.contains("\"prompt_tokens\": 17"), "{}", raw);

    let sb2 = sandbox("usage-estimate");
    let server2 = FakeServer::start(vec![Reply::sse(&[text_frame("estimated completion text", Some("stop"))])]);
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    run_root(&config(&server2.url, 60_000), "sample user prompt", "root", &sb2.state, &mut out2, &mut err2).unwrap();
    let root2 = load_state(&sb2.state).unwrap().agents.last().unwrap().clone();
    assert!(root2.prompt_tokens > 0 && root2.completion_tokens > 0, "{:?}", root2);
}

#[test]
fn grep_and_glob_tools_search_literal_matches_with_bounds() {
    let sb = sandbox("search-tools");
    let dir = sb.root.join("tree");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("a.txt"), "needle one\nother\nneedle again\n").unwrap();
    fs::write(dir.join("sub/c.rs"), "// needle nested\n").unwrap();
    fs::write(dir.join("sub/skip.md"), "NEEDLE uppercase\n").unwrap();
    fs::write(dir.join("binary.bin"), [b'x', 0, b' ', b'n', b'e', b'e', b'd', b'l', b'e']).unwrap();
    let big = "needle big\n".repeat(200_000);
    fs::write(dir.join("huge.txt"), big).unwrap();

    let grep_args = json!({"pattern": "needle", "path": dir.display().to_string()}).to_string();
    let glob_args = json!({"pattern": "**/*.rs", "path": dir.display().to_string()}).to_string();
    let server = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("g1"), Some("grep"), Some(&grep_args), Some("tool_calls"))]),
        Reply::sse(&[tool_frame(0, Some("g2"), Some("glob"), Some(&glob_args), Some("tool_calls"))]),
        Reply::sse(&[text_frame("searched", Some("stop"))]),
    ]);
    let rt = runtime(&server.url, state_with(&sb.root, &sb.state), &sb.state, 60_000);
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    assert_eq!(run_agent_turn(&rt, &a, "find needle", &mut sink).unwrap(), "searched");
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 3);
    let results: Vec<&str> = reqs[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap()).collect();
    assert_eq!(results.len(), 1, "{:?}", results);
    let grep = results[0];
    assert!(grep.contains("a.txt:1: needle one"), "{}", grep);
    assert!(grep.contains("a.txt:3: needle again"), "{}", grep);
    assert!(grep.contains("sub/c.rs:1:"), "{}", grep);
    assert!(!grep.contains("NEEDLE uppercase"), "case must be literal: {}", grep);
    assert!(!grep.contains("binary.bin"), "binary skipped: {}", grep);
    assert!(!grep.contains("huge.txt"), "large file skipped: {}", grep);
    assert!(grep.lines().count() <= 200, "match bound exceeded");
    let glob_result = reqs[2]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool").last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(glob_result.contains("sub/c.rs"), "{}", glob_result);
    assert!(!glob_result.contains("a.txt"), "{}", glob_result);
}

#[test]
fn new_engine_resumes_prior_tool_pairs_from_session_jsonl() {
    let sb = sandbox("resume");
    let prior = vec![
        msg("user", Some("earlier")),
        Message {
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c0".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "write".into(), arguments: "{}".into() },
            }]),
            ..msg("assistant", None)
        },
        Message {
            tool_call_id: Some("c0".into()),
            name: Some("write".into()),
            ..msg("tool", Some("wrote 0 bytes"))
        },
        msg("assistant", Some("earlier answer")),
    ];
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&prior).unwrap() + "\n").unwrap();
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("continued", Some("stop"))])]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&prior).unwrap() + "\n").unwrap();
    assert!(engine.submit("a1", "next question").unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            (_, EngineEvent::Done(_)) => break,
            (_, EngineEvent::Error(e)) => panic!("engine error: {}", e),
            _ => assert!(Instant::now() < deadline, "timed out waiting for Done"),
        }
    }
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 1);
    let msgs = reqs[0]["messages"].as_array().unwrap();
    assert_no_orphans(msgs);
    let contents: Vec<&str> = msgs.iter().map(|m| m["content"].as_str().unwrap_or("")).collect();
    assert!(contents.contains(&"earlier") && contents.contains(&"earlier answer"), "{:?}", contents);
    assert_eq!(contents.last(), Some(&"next question"));
    assert!(msgs.iter().any(|m| m["role"] == "tool" && m["tool_call_id"] == "c0"));
}

#[test]
fn old_state_without_usage_fields_loads_with_defaults() {
    let sb = sandbox("old-state");
    let raw = json!({
        "agents": [{
            "id": "a1", "name": "root", "parent_id": null,
            "workspace": "w1", "cwd": sb.root.display().to_string(),
            "status": "idle", "session_file": "", "created": 1
        }],
        "workspaces": [{"id": "w1", "name": "proj", "path": sb.root.display().to_string()}]
    });
    fs::write(sb.state.join("state.json"), raw.to_string()).unwrap();
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.agents[0].prompt_tokens, 0);
    assert_eq!(state.agents[0].completion_tokens, 0);
}
