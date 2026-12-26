use ordust::{
    create_workspace, load_state, run_agent_turn, ChannelEventSink, Config, Engine, EngineEvent,
    EventSink, IoEventSink, Message, Runtime, State, TuiState, DEFAULT_BASE_URL, DEFAULT_CONTEXT_CAP,
    DEFAULT_MAX_TURNS,
};
use ratatui::{backend::TestBackend, buffer::Buffer, Terminal};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

fn sse_frame(v: Value) -> String {
    format!("data: {}\n\n", v)
}

fn text_frame(text: &str, finish: Option<&str>) -> String {
    sse_frame(json!({"choices": [{"delta": {"content": text}, "finish_reason": finish}]}))
}

fn tool_frame(index: usize, id: &str, name: &str, args: &str, finish: Option<&str>) -> String {
    sse_frame(json!({
        "choices": [{
            "delta": {"tool_calls": [{
                "index": index, "id": id, "type": "function",
                "function": {"name": name, "arguments": args}
            }]},
            "finish_reason": finish
        }]
    }))
}

fn sse_response(frames: &[String]) -> String {
    let body = format!("{}data: [DONE]\n\n", frames.join(""));
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    )
}

struct FakeServer {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    received: mpsc::Receiver<()>,
    gate: Option<mpsc::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

use std::sync::{Arc, Mutex};

impl FakeServer {
    fn start(responses: Vec<String>, gate_first: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (tx, received) = mpsc::channel();
        let (gate_tx, gate_rx) = mpsc::channel();
        let reqs = requests.clone();
        let handle = thread::spawn(move || {
            for (i, resp) in responses.iter().enumerate() {
                let deadline = Instant::now() + Duration::from_secs(20);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            if Instant::now() > deadline {
                                return;
                            }
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => return,
                    }
                };
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    reqs.lock().unwrap().push(v);
                }
                let _ = tx.send(());
                if gate_first && i == 0 {
                    let _ = gate_rx.recv();
                }
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        Self {
            url,
            requests,
            received,
            gate: if gate_first { Some(gate_tx) } else { None },
            handle: Some(handle),
        }
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        if let Some(g) = self.gate.take() {
            let _ = g.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct Sandbox {
    root: PathBuf,
    state: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let state = root.join("state");
    fs::create_dir_all(&state).unwrap();
    Sandbox { root, state }
}

fn config(url: &str) -> Config {
    Config {
        base_url: url.to_string(),
        api_key: "test-key".into(),
        model: "fake-model".into(),
        system_prompt: String::new(),
        context_cap: DEFAULT_CONTEXT_CAP,
        max_turns: DEFAULT_MAX_TURNS,
    }
}

fn agent(id: &str, name: &str, parent_id: Option<&str>, ws: &str, cwd: &Path, state: &Path, status: &str) -> ordust::Agent {
    ordust::Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent_id.map(str::to_string),
        workspace: ws.into(),
        cwd: cwd.display().to_string(),
        status: status.into(),
        session_file: state.join("sessions").join(format!("{}.jsonl", id)).display().to_string(),
        created: 1,
    }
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

#[derive(Default)]
struct VecSink(Vec<EngineEvent>);

impl EventSink for VecSink {
    fn emit(&mut self, event: EngineEvent) {
        self.0.push(event);
    }
}

fn user_contents(req: &Value) -> Vec<String> {
    req["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn queued_prompt_delivered_at_turn_boundary() {
    let sb = sandbox("queue");
    let server = FakeServer::start(vec![
        sse_response(&[text_frame("FIRST", Some("stop"))]),
        sse_response(&[text_frame("SECOND", Some("stop"))]),
    ], true);
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![agent("a1", "root", None, "w1", &sb.root, &sb.state, "idle")],
    };
    let (engine, rx) = Engine::new(config(&server.url), state, sb.state.clone());
    assert!(engine.submit("a1", "first prompt").unwrap());
    server.received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!engine.submit("a1", "second prompt").unwrap(), "second prompt should be queued");
    let gate = server.gate.as_ref().unwrap();
    gate.send(()).unwrap();
    wait_until(|| !engine.is_active("a1"));
    drop(rx);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2, "requests: {:?}", reqs.len());
    assert_eq!(user_contents(&reqs[0]), vec!["first prompt"]);
    assert_eq!(user_contents(&reqs[1]), vec!["first prompt", "second prompt"]);
}

#[test]
fn engine_emits_events_for_tool_turn() {
    let sb = sandbox("events");
    let file = sb.root.join("note.txt");
    let args = json!({"path": file.display().to_string(), "content": "event-body"}).to_string();
    let server = FakeServer::start(vec![
        sse_response(&[text_frame("Working: ", None), tool_frame(0, "c1", "write", &args, Some("tool_calls"))]),
        sse_response(&[text_frame("ALL DONE", Some("stop"))]),
    ], false);
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![agent("a1", "root", None, "w1", &sb.root, &sb.state, "idle")],
    };
    let rt = Arc::new(Runtime {
        state: Mutex::new(state),
        config: config(&server.url),
        state_dir: sb.state.clone(),
        events: None,
    });
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    let out = run_agent_turn(&rt, &a, "write a note", &mut sink).unwrap();
    assert_eq!(out, "ALL DONE");
    assert_eq!(fs::read_to_string(&file).unwrap(), "event-body");
    let events = sink.0;
    assert!(events.contains(&EngineEvent::Status("working".into())), "{:?}", events);
    assert!(events.contains(&EngineEvent::TextDelta("Working: ".into())), "{:?}", events);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::ToolCall { name, .. } if name == "write")), "{:?}", events);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::ToolResult { name, result } if name == "write" && result.contains("wrote 10 bytes"))), "{:?}", events);
    assert!(events.contains(&EngineEvent::Status("done".into())), "{:?}", events);
    assert!(events.contains(&EngineEvent::Done("ALL DONE".into())), "{:?}", events);
    // Headless sink keeps exact stdout/stderr contract.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    {
        let mut io_sink = IoEventSink { out: &mut stdout, err: &mut stderr };
        for e in events {
            io_sink.emit(e);
        }
    }
    assert_eq!(String::from_utf8(stdout).unwrap(), "Working: ALL DONE");
    assert!(String::from_utf8(stderr).unwrap().contains("tool write:"));
}

fn buffer_text(buf: &Buffer) -> String {
    (0..buf.area.height).map(|y| {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>()
    }).collect::<Vec<_>>().join("\n")
}

#[test]
fn test_backend_renders_tree_transcript_and_input() {
    let sb = sandbox("render");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let root = agent("a1", "root-name", None, "w1", &sb.root, &sb.state, "done");
    let kid = agent("a2", "kid-name", Some("a1"), "w1", &sb.root, &sb.state, "working");
    fs::write(sb.state.join("sessions/a1.jsonl"),
        serde_json::to_string(&vec![
            Message { role: "user".into(), content: Some("EARLIER_USER".into()), tool_calls: None, tool_call_id: None, name: None },
            Message { role: "assistant".into(), content: Some("EARLIER_ANSWER".into()), tool_calls: None, tool_call_id: None, name: None },
        ]).unwrap() + "\n").unwrap();
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![root, kid],
    };
    let mut view = TuiState::new(state, &sb.state);
    view.apply_event("a1", &EngineEvent::TextDelta("LIVE_DELTA".into()));
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let text = buffer_text(&buf);
    assert!(text.contains("proj"), "{}", text);
    assert!(text.contains("root-name"), "{}", text);
    assert!(text.contains("kid-name"), "{}", text);
    assert!(text.contains("  ✓ root-name"), "parent row missing: {}", text);
    assert!(text.contains("    ⟳ kid-name"), "indented child row missing: {}", text);
    assert!(text.contains("EARLIER_ANSWER"), "{}", text);
    assert!(text.contains("LIVE_DELTA"), "{}", text);
    assert!(text.contains("Tab") && text.contains("PgUp") && text.contains("w"), "help line missing: {}", text);
    let rev_rows: Vec<u16> = (0..buf.area.height).filter(|&y| buf[(0, y)].modifier.contains(ratatui::style::Modifier::REVERSED)).collect();
    assert!(rev_rows.contains(&(view.selected as u16)), "selected row {} not highlighted; reversed rows: {:?}", view.selected, rev_rows);

    assert_eq!(view.selected_agent().unwrap().id, "a1");
    view.move_selection(1);
    assert_eq!(view.selected_agent().unwrap().id, "a2");
    assert_eq!(view.selected, 2); // workspace row + root + kid
    view.toggle_focus();
    assert!(view.in_input());
    view.toggle_focus();
    assert!(!view.in_input());
    view.scroll_transcript(1);
    assert_eq!(view.scroll, 1);
    view.start_new_workspace(&sb.root);
    assert!(view.in_input());
    assert_eq!(view.input, sb.root.display().to_string());
    assert!(view.handle_input_enter().is_some());
}

#[test]
fn continue_in_tui_loads_session_context() {
    let sb = sandbox("continue");
    let server = FakeServer::start(vec![sse_response(&[text_frame("FOLLOW_UP", Some("stop"))])], false);
    let prior = vec![
        Message { role: "user".into(), content: Some("earlier question".into()), tool_calls: None, tool_call_id: None, name: None },
        Message { role: "assistant".into(), content: Some("earlier answer".into()), tool_calls: None, tool_call_id: None, name: None },
    ];
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&prior).unwrap() + "\n").unwrap();
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![agent("a1", "root", None, "w1", &sb.root, &sb.state, "done")],
    };
    let rt = Arc::new(Runtime {
        state: Mutex::new(state),
        config: config(&server.url),
        state_dir: sb.state.clone(),
        events: None,
    });
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    assert_eq!(run_agent_turn(&rt, &a, "and now this", &mut sink).unwrap(), "FOLLOW_UP");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    let msgs = reqs[0]["messages"].as_array().unwrap();
    let contents: Vec<&str> = msgs.iter().map(|m| m["content"].as_str().unwrap_or("")).collect();
    assert!(contents.contains(&"earlier question"), "{:?}", contents);
    assert!(contents.contains(&"earlier answer"), "{:?}", contents);
    assert_eq!(contents.last(), Some(&"and now this"));
}

#[test]
fn new_workspace_helper_creates_workspace_and_root_agent() {
    let sb = sandbox("newws");
    let dir = sb.root.join("fresh-dir");
    let mut state = State::default();
    let agent = create_workspace(&sb.state, &mut state, &dir).unwrap();
    assert!(dir.is_dir());
    assert_eq!(agent.name, "fresh-dir");
    assert!(agent.parent_id.is_none());
    assert_eq!(agent.workspace, "w1");
    assert_eq!(agent.status, "idle");
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.workspaces.len(), 1);
    assert_eq!(saved.workspaces[0].name, "fresh-dir");
    assert_eq!(saved.workspaces[0].path, dir.display().to_string());
    assert_eq!(saved.agents.len(), 1);
    assert_eq!(saved.agents[0].id, agent.id);
}

#[test]
fn channel_sink_tags_events_with_agent_id() {
    let (tx, rx) = mpsc::channel();
    let mut sink = ChannelEventSink { agent_id: "a1".into(), tx };
    sink.emit(EngineEvent::Status("working".into()));
    let (id, ev) = rx.try_recv().unwrap();
    assert_eq!(id, "a1");
    assert_eq!(ev, EngineEvent::Status("working".into()));
    // keep env usage explicit for parity with run
    let _ = env::var("ORDUST_STATE_DIR").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
}

#[test]
fn tui_feedback_shows_queued_count_error_and_model() {
    let sb = sandbox("feedback");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![agent("a1", "root-name", None, "w1", &sb.root, &sb.state, "working")],
    };
    let mut view = TuiState::with_model(state, &sb.state, "fake-model");
    view.sync_queued([("a1".into(), 2)].into_iter().collect());
    view.apply_event("a1", &EngineEvent::Error("turn failed: bad stream".into()));
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();
    let text = buffer_text(terminal.backend().buffer());
    assert!(text.contains("2 queued"), "{}", text);
    assert!(text.contains("error: turn failed: bad stream"), "{}", text);
    assert!(text.contains("model: fake-model"), "{}", text);
    assert!(text.contains("Tab") && text.contains("PgUp") && text.contains("w"), "{}", text);
}

#[test]
fn run_root_reconciles_stale_working_agents() {
    let sb = sandbox("reconcile-run");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("OK", Some("stop"))])], false);
    let stale = agent("stale", "stale-agent", None, "w1", &sb.root, &sb.state, "working");
    let state = State {
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string() }],
        agents: vec![stale],
    };
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::run_root(&config(&server.url), "hello", "root", &sb.state, &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents.iter().find(|a| a.id == "stale").unwrap().status, "idle");
    assert_eq!(saved.agents.iter().find(|a| a.name == "root").unwrap().status, "done");
}
