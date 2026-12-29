use ordust::{
    create_workspace, load_state, run_agent_turn, ChannelEventSink, Config, Engine, EngineEvent,
    EventSink, IoEventSink, Message, Runtime, State, DEFAULT_BASE_URL, DEFAULT_CONTEXT_CAP,
    DEFAULT_MAX_TURNS,
};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
pub(crate) fn sse_frame(v: Value) -> String {
    format!("data: {}\n\n", v)
}
pub(crate) fn text_frame(text: &str, finish: Option<&str>) -> String {
    sse_frame(json!({"choices": [{"delta": {"content": text}, "finish_reason": finish}]}))
}
pub(crate) fn tool_frame(index: usize, id: &str, name: &str, args: &str, finish: Option<&str>) -> String {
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
pub(crate) fn sse_response(frames: &[String]) -> String {
    let body = format!("{}data: [DONE]\n\n", frames.join(""));
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    )
}
pub(crate) struct FakeServer {
    pub(crate) url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    received: mpsc::Receiver<()>,
    gate: Option<mpsc::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}
impl FakeServer {
    pub(crate) fn start(responses: Vec<String>, gate_first: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (tx, received) = mpsc::channel();
        let (gate_tx, gate_rx) = mpsc::channel();
        let reqs = requests.clone();
        let handle = thread::spawn(move || {
            for (i, resp) in responses.iter().enumerate() {
                'accept: loop {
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
                let mut path = String::new();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if path.is_empty() {
                        path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                if path.starts_with("/models") {
                    let resp = "{\"data\":[]}";
                    let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp).as_bytes());
                    let _ = stream.flush();
                    continue 'accept;
                }
                let decoded = if body.starts_with(&[0x1f, 0x8b]) { crate::common::decode_gzip(&body) } else { body };
                if let Ok(v) = serde_json::from_slice::<Value>(&decoded) {
                    reqs.lock().unwrap().push(v);
                }
                let _ = tx.send(());
                if gate_first && i == 0 {
                    let _ = gate_rx.recv();
                }
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                break;
                }
            }
        });
        Self { url, requests, received, gate: if gate_first { Some(gate_tx) } else { None }, handle: Some(handle) }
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
pub(crate) struct Sandbox {
    pub(crate) root: PathBuf,
    pub(crate) state: PathBuf,
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
pub(crate) fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let state = root.join("state");
    fs::create_dir_all(&state).unwrap();
    Sandbox { root, state }
}
pub(crate) fn config(url: &str) -> Config {
    Config {
        permission_mode: ordust::PermissionMode::Yolo,
        base_url: url.to_string(),
        api_key: "test-key".into(),
        model: "fake-model".into(),
        provider: None,
        tool_output_cap: 4096,
        max_session_tokens: 250_000,
        system_prompt: String::new(),
        context_cap: DEFAULT_CONTEXT_CAP,
        context_cap_explicit: true,
        max_turns: DEFAULT_MAX_TURNS,
        max_retries: 3,
        retry_base_ms: 10,
        request_timeout_s: 30,
        acceptance_timeout_s: 600,
        headers: std::collections::HashMap::new(),
        credential: std::sync::Arc::new(std::sync::Mutex::new(None)),
        worktree_root: std::path::PathBuf::from("/tmp/ordust-scratch/worktrees"),
        editor_cmd: None,
        notifications: true,
        pricing: std::collections::HashMap::new(),
        fallback_models: Vec::new(),
        max_cost_usd: None,
    }
}
pub(crate) fn agent(id: &str, name: &str, parent_id: Option<&str>, ws: &str, cwd: &Path, state: &Path, status: &str) -> ordust::Agent {
    ordust::Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent_id.map(str::to_string),
        workspace: ws.into(),
        cwd: cwd.display().to_string(),
        status: status.into(),
        session_file: state.join("sessions").join(format!("{}.jsonl", id)).display().to_string(),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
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
pub(crate) fn state_for(sb: &Sandbox) -> State {
    State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string(), system_prompt: None, acceptance_cmd: None, verify: None }],
        agents: vec![agent("a1", "root", None, "w1", &sb.root, &sb.state, "idle")],
    }
}
pub(crate) fn runtime(url: &str, state: State, state_dir: &Path) -> Arc<Runtime> {
    Arc::new(Runtime {
        state: Mutex::new(state), config: config(url), state_dir: state_dir.to_path_buf(),
        events: None, asks: Mutex::new(std::collections::HashMap::new()),
        ask_condvar: std::sync::Condvar::new(), cancels: Mutex::new(std::collections::HashMap::new()),
        active: Mutex::new(std::collections::HashSet::new()), active_condvar: std::sync::Condvar::new(),
        owned_agents: Mutex::new(std::collections::HashSet::new()),
    })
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
    let server = FakeServer::start(vec![sse_response(&[text_frame("FIRST", Some("stop"))]), sse_response(&[text_frame("SECOND", Some("stop"))])], true);
    let state = state_for(&sb);
    let (engine, rx) = Engine::new(config(&server.url), state, sb.state.clone());
    assert!(engine.submit("a1", "first prompt").unwrap());
    server.received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!engine.submit("a1", "second prompt").unwrap(), "second prompt should be queued");
    let gate = server.gate.as_ref().unwrap();
    gate.send(()).unwrap();
    wait_until(|| !engine.is_active("a1"));
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2, "requests: {:?}", reqs.len());
    assert_eq!(user_contents(&reqs[0]), vec!["first prompt"]);
    assert_eq!(user_contents(&reqs[1]), vec!["first prompt", "second prompt"]);
    let mut events = Vec::new();
    while let Ok((_, e)) = rx.try_recv() {
        events.push(e);
    }
    let user_at = events.iter().position(|e| matches!(e, EngineEvent::UserPrompt(p) if p == "second prompt"));
    let done_at = events.iter().position(|e| matches!(e, EngineEvent::Done(_)));
    assert!(user_at.is_some(), "queued prompt should emit UserPrompt");
    assert!(done_at.is_some_and(|d| user_at.unwrap() < d), "queued UserPrompt must precede Done");
    let dones: Vec<&str> = events.iter().filter_map(|e| match e {
        EngineEvent::Done(t) => Some(t.as_str()),
        _ => None,
    }).collect();
    assert_eq!(dones, vec!["SECOND"]);
}
#[test]
fn engine_emits_events_for_tool_turn() {
    let sb = sandbox("events");
    let file = sb.root.join("note.txt");
    let args = json!({"path": file.display().to_string(), "content": "event-body"}).to_string();
    let server = FakeServer::start(vec![sse_response(&[text_frame("Working: ", None), tool_frame(0, "c1", "write", &args, Some("tool_calls"))]), sse_response(&[text_frame("ALL DONE", Some("stop"))])], false);
    let state = state_for(&sb);
    let rt = runtime(&server.url, state, &sb.state);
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
#[test]
fn continue_in_gui_loads_session_context() {
    let sb = sandbox("continue");
    let server = FakeServer::start(vec![sse_response(&[text_frame("FOLLOW_UP", Some("stop"))])], false);
    let prior = vec![
        Message { role: "user".into(), content: Some("earlier question".into()),
        reasoning: None, images: None, tool_calls: None, tool_call_id: None, name: None },
        Message { role: "assistant".into(), content: Some("earlier answer".into()),
        reasoning: None, images: None, tool_calls: None, tool_call_id: None, name: None },
    ];
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&prior).unwrap() + "\n").unwrap();
    let state = State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string(), system_prompt: None, acceptance_cmd: None, verify: None }],
        agents: vec![agent("a1", "root", None, "w1", &sb.root, &sb.state, "done")],
    };
    let rt = runtime(&server.url, state, &sb.state);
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
    let _ = env::var("ORDUST_STATE_DIR").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
}
#[test]
fn run_root_reconciles_stale_working_agents() {
    let sb = sandbox("reconcile-run");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("OK", Some("stop"))])], false);
    let stale = agent("stale", "stale-agent", None, "w1", &sb.root, &sb.state, "working");
    let state = State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string(), system_prompt: None, acceptance_cmd: None, verify: None }],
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
#[test]
fn bash_tool_passes_agent_id_and_state_dir() {
    let sb = sandbox("bash-env");
    let command = "printf '%s|%s' \"$ORDUST_AGENT_ID\" \"$ORDUST_STATE_DIR\"";
    let args = json!({"command": command}).to_string();
    let server = FakeServer::start(vec![sse_response(&[tool_frame(0, "c1", "bash", &args, Some("tool_calls"))]), sse_response(&[text_frame("OK", Some("stop"))])], false);
    let state = state_for(&sb);
    let rt = runtime(&server.url, state, &sb.state);
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    assert_eq!(run_agent_turn(&rt, &a, "check env", &mut sink).unwrap(), "OK");
    let result = sink.0.iter().find_map(|e| match e {
        EngineEvent::ToolResult { name, result } if name == "bash" => Some(result.as_str()),
        _ => None,
    }).unwrap();
    assert!(result.contains(&format!("a1|{}", sb.state.display())), "{}", result);
}
#[test]
fn run_root_with_parent_links_child_and_sets_profile() {
    let sb = sandbox("parent-link");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("WORKER_OK", Some("stop"))])], false);
    let state = state_for(&sb);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "do task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    let child = saved.agents.iter().find(|a| a.name == "worker-one").unwrap();
    assert_eq!(child.parent_id.as_deref(), Some("a1"));
    assert_eq!(child.workspace, "w1");
    assert_eq!(child.cwd, std::env::current_dir().unwrap().display().to_string());
    assert_eq!(child.profile, "worker");
    let reqs = server.requests();
    let sys = reqs[0]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "system").and_then(|m| m["content"].as_str()).unwrap_or("");
    assert_eq!(sys.matches("## Role profile: worker (source:").count(), 1, "{}", sys);
    assert!(!sys.contains("## Role profile: angel"), "{}", sys);
}
#[test]
fn run_cli_with_parent_env_links_and_avoids_duplicate_profile() {
    let sb = sandbox("cli-parent");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("CLI_OK", Some("stop"))])], false);
    let state = state_for(&sb);
    ordust::save_state(&sb.state, &state).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .args(["run", "--name", "worker-one", "--profile", "worker"])
        .current_dir(&sb.root)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("OPENAI_BASE_URL", &server.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("ORDUST_PARENT_ID", "a1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let saved = load_state(&sb.state).unwrap();
    let child = saved.agents.iter().find(|a| a.name == "worker-one").unwrap();
    assert_eq!(child.parent_id.as_deref(), Some("a1"));
    assert_eq!(child.workspace, "w1");
    assert_eq!(child.profile, "worker");
    let reqs = server.requests();
    let sys = reqs[0]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "system").and_then(|m| m["content"].as_str()).unwrap_or("");
    assert_eq!(sys.matches("## Role profile: worker (source:").count(), 1, "{}", sys);
    assert!(!sys.contains("## Role profile: angel"), "{}", sys);
}
#[test]
fn run_root_json_skips_stale_reconcile_when_live_gui_exists() {
    let sb = sandbox("live-gui-run");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("OK", Some("stop"))])], false);
    let stale = agent("stale", "stale-agent", None, "w1", &sb.root, &sb.state, "working");
    let state = State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string(), system_prompt: None, acceptance_cmd: None, verify: None }],
        agents: vec![stale],
    };
    ordust::save_state(&sb.state, &state).unwrap();
    let info = serde_json::json!({
        "pid": std::process::id(),
        "exe": "ordust",
        "args": [],
        "socket": "control.sock",
        "started": 0u64,
    });
    fs::write(sb.state.join("instance.json"), info.to_string()).unwrap();
    let result = ordust::run_root_json(&config(&server.url), "hello", "root", &sb.state);
    assert_eq!(result["ok"], true);
    assert_eq!(result["text"], "OK");
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents.iter().find(|a| a.id == "stale").unwrap().status, "working");
    assert_eq!(saved.agents.iter().find(|a| a.name == "root").unwrap().status, "done");
}
#[test]
fn submit_refuses_external_working_agent() {
    let sb = sandbox("external-working");
    let server = FakeServer::start(vec![sse_response(&[text_frame("SHOULD NOT RUN", Some("stop"))])], false);
    let mut st = state_for(&sb);
    st.agents[0].status = "working".into();
    let (engine, _rx) = Engine::new(config(&server.url), st, sb.state.clone());
    let err = engine.submit("a1", "duplicate prompt").unwrap_err();
    assert!(err.contains("working"), "{}", err);
    assert!(!engine.is_active("a1") && engine.queued_counts().is_empty());
    assert!(server.requests().is_empty());
}
#[test]
fn bash_and_verify_shells_have_null_stdin() {
    let sb = sandbox("null-stdin");
    let args = json!({"command": "readlink /proc/self/fd/0"}).to_string();
    let server = FakeServer::start(vec![sse_response(&[tool_frame(0, "c1", "bash", &args, Some("tool_calls"))]), sse_response(&[text_frame("OK", Some("stop"))])], false);
    let mut st = state_for(&sb);
    st.workspaces[0].acceptance_cmd = Some("readlink /proc/self/fd/0".into());
    let (engine, rx) = Engine::new(config(&server.url), st, sb.state.clone());
    engine.submit("a1", "check stdin").unwrap();
    wait_until(|| !engine.is_active("a1"));
    let bash = rx.try_iter().find_map(|(_, e)| match e {
        EngineEvent::ToolResult { name, result } if name == "bash" => Some(result), _ => None,
    }).unwrap();
    assert!(bash.contains("/dev/null"), "{}", bash);
    let verified = engine.verify_workspace("w1", true).unwrap();
    assert_eq!(verified.status, "passed", "{}", verified.output_tail);
    assert!(verified.output_tail.contains("/dev/null"), "{}", verified.output_tail);
}
