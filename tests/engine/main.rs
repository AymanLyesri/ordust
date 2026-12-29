#[path = "../common/mod.rs"]
mod common;

#[path = "../agent_tree.rs"]
mod agent_tree;
#[path = "../ask_user.rs"]
mod ask_user;
#[path = "../cancel.rs"]
mod cancel;
#[path = "../engine.rs"]
mod engine;
#[path = "../hardening.rs"]
mod hardening;
#[path = "../notifications.rs"]
mod notifications;
#[path = "../packaging.rs"]
mod packaging;
#[path = "../permission.rs"]
mod permission;
#[path = "../provider_cost.rs"]
mod provider_cost;
mod reuse;

mod streaming {
    use super::common::{load_session_history, runtime, sse_frame, sse_response, state_with, sandbox, text_frame, tool_frame, usage_frame, FakeServer, Reply, VecSink};
    use ordust::{run_agent_turn, EngineEvent, Phase};
    use serde_json::json;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::Arc;

    fn reasoning_frame(text: &str, finish: Option<&str>) -> String {
        sse_frame(json!({"choices": [{"delta": {"reasoning_content": text}, "finish_reason": finish}]}))
    }

    fn reasoning_alt_frame(text: &str) -> String {
        sse_frame(json!({"choices": [{"delta": {"reasoning": text}}]}))
    }

    #[test]
    fn reasoning_deltas_emit_thinking_delta_and_persist_without_roundtripping() {
        let sb = sandbox("stream-reasoning");
        let body = sse_response(&[
            reasoning_frame("THINK_SECRET_ONE ", None),
            reasoning_alt_frame("THINK_SECRET_TWO"),
            text_frame("visible answer", Some("stop")),
            usage_frame(10, 7),
        ]);
        let server = FakeServer::start(vec![Reply::Raw(body)]);
        let state = state_with(&sb.root, &sb.state);
        let rt = runtime(&server.url, state.clone(), &sb.state, 100_000);
        let mut sink = VecSink::default();
        let text = run_agent_turn(&rt, &state.agents[0], "question", &mut sink).unwrap();
        assert_eq!(text, "visible answer");

        let thinking: Vec<&str> = sink.0.iter().filter_map(|e| match e {
            EngineEvent::ThinkingDelta(s) => Some(s.as_str()),
            _ => None,
        }).collect();
        assert_eq!(thinking, vec!["THINK_SECRET_ONE ", "THINK_SECRET_TWO"]);
        let phases: Vec<Phase> = sink.0.iter().filter_map(|e| match e {
            EngineEvent::Phase(p) => Some(*p),
            _ => None,
        }).collect();
        assert_eq!(phases, vec![Phase::Sending, Phase::Sent, Phase::Thinking, Phase::Replying, Phase::Done]);

        let history = load_session_history(&sb.state, "a1");
        let assistant = history.iter().find(|m| m.role == "assistant").unwrap();
        assert_eq!(assistant.reasoning.as_deref(), Some("THINK_SECRET_ONE THINK_SECRET_TWO"));
        assert_eq!(assistant.content.as_deref(), Some("visible answer"));
        let serialized = serde_json::to_string(&history).unwrap();
        assert!(serialized.contains("THINK_SECRET_ONE THINK_SECRET_TWO"));

        let server2 = FakeServer::start(vec![Reply::sse(&[text_frame("second answer", Some("stop"))])]);
        let rt2 = runtime(&server2.url, state.clone(), &sb.state, 100_000);
        let mut sink2 = VecSink::default();
        assert_eq!(run_agent_turn(&rt2, &state.agents[0], "follow up", &mut sink2).unwrap(), "second answer");
        let sent = server2.stream_requests();
        assert_eq!(sent.len(), 1);
        let sent_str = sent[0].to_string();
        assert!(!sent_str.contains("THINK_SECRET"), "reasoning leaked to provider: {}", sent_str);
        assert!(sent_str.contains("visible answer"));
        let agent_state = rt.state.lock().unwrap().agents[0].clone();
        assert_eq!(agent_state.completion_tokens, 7);
        assert_eq!(agent_state.prompt_tokens, 10);
    }

    #[test]
    fn bash_emits_live_tool_output_chunks_before_exit() {
        let sb = sandbox("stream-bash");
        let cmd = "printf 'CHUNK_ONE\\n'; sleep 0.2; printf 'CHUNK_TWO\\n'";
        let calls = tool_frame(0, Some("call_bash"), Some("bash"), Some(&json!({"command": cmd}).to_string()), Some("tool_calls"));
        let server = FakeServer::start(vec![
            Reply::sse(&[calls]),
            Reply::sse(&[text_frame("finished", Some("stop"))]),
        ]);
        let state = state_with(&sb.root, &sb.state);
        let rt = runtime(&server.url, state.clone(), &sb.state, 100_000);
        let mut sink = VecSink::default();
        let text = run_agent_turn(&rt, &state.agents[0], "run it", &mut sink).unwrap();
        assert_eq!(text, "finished");

        let events = &sink.0;
        let call_idx = events.iter().position(|e| matches!(e, EngineEvent::ToolCall { name, .. } if name == "bash")).unwrap();
        let result_idx = events.iter().position(|e| matches!(e, EngineEvent::ToolResult { name, .. } if name == "bash")).unwrap();
        let output_chunks: Vec<&str> = events.iter().filter_map(|e| match e {
            EngineEvent::ToolOutput { name, chunk } if name == "bash" => Some(chunk.as_str()),
            _ => None,
        }).collect();
        assert!(!output_chunks.is_empty(), "expected live bash output chunks");
        let joined = output_chunks.join("");
        assert!(joined.contains("CHUNK_ONE"), "missing first chunk in {:?}", joined);
        assert!(joined.contains("CHUNK_TWO"), "missing second chunk in {:?}", joined);
        let first_output_idx = events.iter().position(|e| matches!(e, EngineEvent::ToolOutput { .. })).unwrap();
        assert!(call_idx < first_output_idx && first_output_idx < result_idx);
        let phases: Vec<Phase> = events.iter().filter_map(|e| match e {
            EngineEvent::Phase(p) => Some(*p),
            _ => None,
        }).collect();
        assert_eq!(phases.first(), Some(&Phase::Sending));
        assert!(phases.contains(&Phase::Executing));
        assert_eq!(phases.iter().filter(|p| **p == Phase::Sending).count(), 2);
        assert!(matches!(&events[result_idx], EngineEvent::ToolResult { result, .. } if result.contains("CHUNK_ONE") && result.contains("CHUNK_TWO") && result.contains("exit code: 0")));

        let history = load_session_history(&sb.state, "a1");
        let tool_msgs: Vec<&str> = history.iter().filter(|m| m.role == "tool")
            .filter_map(|m| m.content.as_deref()).collect();
        assert_eq!(tool_msgs.len(), 1);
        assert!(tool_msgs[0].contains("CHUNK_ONE") && tool_msgs[0].contains("CHUNK_TWO"));
        assert_eq!(history.iter().filter(|m| m.role == "assistant").count(), 2);
    }

    #[test]
    fn bash_live_output_preserves_cap_on_tool_result() {
        let sb = sandbox("stream-bash-cap");
        let cmd = "awk 'BEGIN { for (i = 0; i < 4000; i++) print \"LINE_XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX\"; }'";
        let calls = tool_frame(0, Some("call_big"), Some("bash"), Some(&json!({"command": cmd}).to_string()), Some("tool_calls"));
        let server = FakeServer::start(vec![
            Reply::sse(&[calls]),
            Reply::sse(&[text_frame("done", Some("stop"))]),
        ]);
        let state = state_with(&sb.root, &sb.state);
        let mut rt = runtime(&server.url, state.clone(), &sb.state, 100_000);
        Arc::get_mut(&mut rt).unwrap().config.tool_output_cap = 1024;
        let mut sink = VecSink::default();
        run_agent_turn(&rt, &state.agents[0], "run big", &mut sink).unwrap();
        let result = sink.0.iter().find_map(|e| match e {
            EngineEvent::ToolResult { name, result } if name == "bash" => Some(result.clone()),
            _ => None,
        }).unwrap();
        assert!(result.len() <= 1024, "tool result exceeded cap: {}", result.len());
        assert!(result.contains("truncated"));
        assert!(sink.0.iter().any(|e| matches!(e, EngineEvent::ToolOutput { .. })));
    }

    #[test]
    fn headless_json_stdout_stays_clean_with_streaming_events() {
        let sb = sandbox("stream-headless-json");
        let calls = tool_frame(0, Some("call_bash"), Some("bash"), Some(&json!({"command": "printf 'LIVE_OUT\\n'"}).to_string()), Some("tool_calls"));
        let body = sse_response(&[
            reasoning_frame("HIDDEN_REASONING ", None),
            calls,
        ]);
        let final_body = sse_response(&[
            reasoning_frame("HIDDEN_REASONING_2 ", None),
            text_frame("ANSWER_OK", Some("stop")),
        ]);
        let server = FakeServer::start(vec![Reply::Raw(body), Reply::Raw(final_body)]);
        let mut child = Command::new(env!("CARGO_BIN_EXE_ordust"))
            .args(["run", "--json", "--state-dir", &sb.state.display().to_string()])
            .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
            .env("OPENAI_BASE_URL", &server.url)
            .env("OPENAI_API_KEY", "test-key")
            .env("ORDUST_MODEL", "fake-model")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"go").unwrap();
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let value: serde_json::Value = serde_json::from_str(stdout.trim()).expect("stdout must be pure JSON");
        assert_eq!(value["ok"], json!(true));
        assert_eq!(value["text"], json!("ANSWER_OK"));
        assert_eq!(value["tool_calls"], json!(1));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("HIDDEN_REASONING"));
        assert!(!stderr.contains("LIVE_OUT"));
    }
}
