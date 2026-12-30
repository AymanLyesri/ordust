use crate::common::{sandbox, sse_frame, sse_response, text_frame, FakeServer, Reply};
use ordust::control::{self, ControlResponse};
use ordust::gui::model::{messages_to_lines, GuiState, Phase, TranscriptKind};
use ordust::{EngineEvent, EVENT_OP};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

fn reasoning_frame(text: &str, finish: Option<&str>) -> String {
    sse_frame(json!({"choices": [{"delta": {"reasoning_content": text}, "finish_reason": finish}]}))
}

fn two_agent_state(root: &std::path::Path, state_dir: &std::path::Path) -> ordust::State {
    let mk = |id: &str| ordust::Agent {
        id: id.into(), name: id.into(), parent_id: None, workspace: "w1".into(),
        cwd: root.display().to_string(), status: "idle".into(),
        session_file: state_dir.join("sessions").join(format!("{}.jsonl", id)).display().to_string(),
        created: 1, prompt_tokens: 0, completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(), pending_approval: None,
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0,
        profile: "angel".into(), parent_notified: false, ..Default::default()
    };
    ordust::State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace {
            id: "w1".into(), name: "proj".into(), path: root.display().to_string(),
            system_prompt: None
        }],
        agents: vec![mk("a1"), mk("ext")], ..Default::default()
    }
}

fn write_instance(state_dir: &std::path::Path, listener: &UnixListener) {
    let info = json!({
        "pid": std::process::id(),
        "exe": "ordust-test",
        "args": [],
        "socket": listener.local_addr().unwrap().as_pathname().unwrap().to_string_lossy().to_string(),
        "started": 1u64
    });
    std::fs::write(state_dir.join("instance.json"), serde_json::to_string_pretty(&info).unwrap()).unwrap();
}

struct MockGui {
    sock: String,
    state_dir: std::path::PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockGui {
    fn start(state_dir: &std::path::Path, received: Arc<Mutex<Vec<EngineEvent>>>) -> Self {
        let listener = UnixListener::bind(state_dir.join("control.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        write_instance(state_dir, &listener);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let log = Arc::clone(&received);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
                        if let Ok(Some(req)) = control::read_request(&mut stream) {
                                                    let resp = if req.op == EVENT_OP {
                                                                match ordust::parse_event_args(&req.args) {
                                    Some((_, event)) => {
                                                                                log.lock().unwrap().push(event);
                                        ControlResponse { ok: true, data: json!({"ok": true}), error: String::new() }
                                    }
                                    None => ControlResponse { ok: false, data: Value::Null, error: "invalid payload".into() },
                                }
                            } else {
                                ControlResponse { ok: false, data: Value::Null, error: "unknown op".into() }
                            };
                            let _ = control::write_response(&mut stream, &resp);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
        });
        Self { sock: state_dir.join("control.sock").display().to_string(), state_dir: state_dir.to_path_buf(), stop, handle: Some(handle) }
    }
}

impl Drop for MockGui {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(self.state_dir.join("instance.json"));
        let _ = std::fs::remove_file(&self.sock);
    }
}

#[test]
fn engine_event_serde_roundtrip_applies_to_gui_model() {
    let events = vec![
        EngineEvent::Phase(Phase::Thinking),
        EngineEvent::ThinkingDelta("weighing ".into()),
        EngineEvent::ThinkingDelta("options".into()),
        EngineEvent::TextDelta("answer".into()),
        EngineEvent::Done("answer".into()),
    ];
    let encoded: Vec<String> = events.iter().map(|e| serde_json::to_string(e).unwrap()).collect();
    let decoded: Vec<EngineEvent> = encoded.iter().map(|e| serde_json::from_str(e).unwrap()).collect();
    assert_eq!(decoded, events);

    let sb = sandbox("event-roundtrip");
    let state = two_agent_state(&sb.root, &sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    view.select_agent("ext");
    view.apply_event("ext", &decoded[0]);
    assert_eq!(view.phases.get("ext"), Some(&Phase::Thinking));
    view.apply_event("ext", &decoded[1]);
    view.apply_event("ext", &decoded[2]);
    assert_eq!(view.transcripts["ext"].last().unwrap().kind, TranscriptKind::Thinking);
    assert_eq!(view.transcripts["ext"].last().unwrap().text, "weighing options");
    view.apply_event("ext", &decoded[3]);
    assert_eq!(view.transcripts["ext"].last().unwrap().text, "answer");
    view.apply_event("ext", &EngineEvent::Status("idle".into()));
    assert_eq!(view.phases.get("ext"), None);
    view.apply_event("ext", &EngineEvent::Phase(Phase::Replying));
    view.apply_event("ext", &decoded[4]);
    assert_eq!(view.phases.get("ext"), None);
    assert!(view.status_line.contains("done"));
}

#[test]
fn persisted_reasoning_renders_and_survives_done_reconcile() {
    let sb = sandbox("reasoning-history");
    let body = sse_response(&[
        reasoning_frame("HIDDEN_PLAN ", None),
        reasoning_frame("step two", None),
        text_frame("visible answer", Some("stop")),
    ]);
    let server = FakeServer::start(vec![Reply::Raw(body)]);
    let state = two_agent_state(&sb.root, &sb.state);
    let rt = crate::common::runtime(&server.url, state.clone(), &sb.state, 100_000);
    let mut sink = crate::common::VecSink::default();
    assert_eq!(ordust::run_agent_turn(&rt, &state.agents[1], "question", &mut sink).unwrap(), "visible answer");

    let history = ordust::load_session_history(&sb.state, "ext");
    let lines = messages_to_lines(&history);
    let think_idx = lines.iter().position(|l| l.kind == TranscriptKind::Thinking).unwrap();
    assert_eq!(lines[think_idx].text, "HIDDEN_PLAN step two");
    let answer_idx = lines.iter().position(|l| l.kind == TranscriptKind::Assistant && l.text == "visible answer").unwrap();
    assert_eq!(answer_idx, think_idx + 1);

    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    view.select_agent("ext");
    assert!(view.transcript_lines().iter().any(|l| l.kind == TranscriptKind::Thinking && l.text == "HIDDEN_PLAN step two"));
    view.apply_event("ext", &EngineEvent::Phase(Phase::Thinking));
    view.apply_event("ext", &EngineEvent::Done("visible answer".into()));
    assert_eq!(view.phases.get("ext"), None);
    assert!(view.transcript_lines().iter().any(|l| l.kind == TranscriptKind::Thinking && l.text == "HIDDEN_PLAN step two"));
    assert!(view.transcript_lines().iter().any(|l| l.kind == TranscriptKind::Assistant && l.text == "visible answer"));
}

#[test]
fn forwarder_pushes_events_with_gui_and_drops_without_one() {
    let sb = sandbox("push-with-gui");
    let body = sse_response(&[
        reasoning_frame("thinking local", None),
        text_frame("final answer", Some("stop")),
    ]);
    let server = FakeServer::start(vec![Reply::Raw(body.clone()), Reply::Raw(body)]);
    let state = two_agent_state(&sb.root, &sb.state);
    let rt = crate::common::runtime(&server.url, state.clone(), &sb.state, 100_000);
    let mut sink = crate::common::VecSink::default();
    let started = std::time::Instant::now();
    {
        let mut pushed = ordust::EventPushSink::new(&mut sink, &sb.state, "ext");
        assert_eq!(ordust::run_agent_turn(&rt, &state.agents[1], "question", &mut pushed).unwrap(), "final answer");
    }
    assert!(started.elapsed() < Duration::from_secs(5), "headless turn slowed down: {:?}", started.elapsed());
    assert!(sink.0.iter().any(|e| matches!(e, EngineEvent::ThinkingDelta(s) if s == "thinking local")), "sink lost thinking: {:?}", sink.0);

    let received = Arc::new(Mutex::new(Vec::new()));
    let gui = MockGui::start(&sb.state, Arc::clone(&received));
    for _ in 0..50 {
        if sb.state.join("control.sock").exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let rt2 = crate::common::runtime(&server.url, state.clone(), &sb.state, 100_000);
    let mut sink2 = crate::common::VecSink::default();
    {
        let mut pushed = ordust::EventPushSink::new(&mut sink2, &sb.state, "ext");
        assert_eq!(ordust::run_agent_turn(&rt2, &state.agents[1], "question with gui", &mut pushed).unwrap(), "final answer");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        if received.lock().unwrap().len() >= sink2.0.len() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let events = received.lock().unwrap().clone();
    assert!(events.iter().any(|e| e == &EngineEvent::Phase(Phase::Thinking)), "missing phase in {:?}", events);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Done(_))), "missing done in {:?}", events);
    drop(events);
    drop(gui);
}

#[test]
fn forwarder_does_not_block_on_nonreading_listener() {
    let sb = sandbox("push-slow-listener");
    let body = sse_response(&[text_frame("final answer", Some("stop"))]);
    let server = FakeServer::start(vec![Reply::Raw(body)]);
    let state = two_agent_state(&sb.root, &sb.state);
    let rt = crate::common::runtime(&server.url, state.clone(), &sb.state, 100_000);

    let listener = UnixListener::bind(sb.state.join("control.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    write_instance(&sb.state, &listener);
    let held = thread::spawn(move || {
        let _stream: Vec<UnixStream> = (0..8).map_while(|_| listener.accept().ok().map(|(s, _)| s)).collect();
        thread::sleep(Duration::from_secs(2));
    });
    let mut sink = crate::common::VecSink::default();
    let started = std::time::Instant::now();
    {
        let mut pushed = ordust::EventPushSink::new(&mut sink, &sb.state, "ext");
        assert_eq!(ordust::run_agent_turn(&rt, &state.agents[1], "question", &mut pushed).unwrap(), "final answer");
    }
    let elapsed = started.elapsed();
    let _ = std::fs::remove_file(sb.state.join("instance.json"));
    let _ = std::fs::remove_file(sb.state.join("control.sock"));
    held.join().unwrap();
    assert!(elapsed < Duration::from_secs(5), "turn blocked on nonreading listener: {:?}", elapsed);
}

#[test]
fn malformed_event_op_returns_error_without_panic() {
    let sb = sandbox("malformed-event-op");
    let state = two_agent_state(&sb.root, &sb.state);
    let view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    assert!(ordust::parse_event_args(&json!({})).is_none());
    assert!(ordust::parse_event_args(&json!({"agent": "ext", "event": {"unknown": 1}})).is_none());
    assert!(ordust::parse_event_args(&json!({"agent": "", "event": "Done"})).is_none());
        assert_eq!(ordust::parse_event_args(&json!({"agent": "ext", "event": serde_json::to_value(&EngineEvent::Phase(Phase::Thinking)).unwrap()})), Some(("ext".into(), EngineEvent::Phase(Phase::Thinking))));
    assert_eq!(EVENT_OP, "event");
    assert!(view.phases.is_empty());

    let received = Arc::new(Mutex::new(Vec::new()));
    let gui = MockGui::start(&sb.state, received);
    let mut stream = UnixStream::connect(&gui.sock).unwrap();
    stream.write_all(b"{\"op\":\"event\",\"args\":{\"agent\":\"ghost\",\"event\":\"Done\"}}\n").unwrap();
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line).unwrap();
    let resp: ControlResponse = serde_json::from_str(&line).unwrap();
    assert!(!resp.ok);

    let mut stream2 = UnixStream::connect(&gui.sock).unwrap();
    stream2.write_all(b"{\"op\":\"event\",\"args\":{\"agent\":\"ext\",\"event\":{\"Unknown\":1}}}\n").unwrap();
    let mut line2 = String::new();
    BufReader::new(&mut stream2).read_line(&mut line2).unwrap();
    let resp2: ControlResponse = serde_json::from_str(&line2).unwrap();
    assert!(!resp2.ok);
    drop(gui);
}
