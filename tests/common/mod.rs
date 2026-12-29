#![allow(dead_code)]
#[allow(unused_imports)]
pub use ordust::{load_session_history, load_state, run_agent_turn, run_root, save_state, Agent, Config, Engine, EngineEvent, EventSink, Message, Runtime, State, Workspace};
pub use serde_json::{json, Value};
pub use std::fs;
pub use std::io::Write;
pub use std::time::{Duration, Instant};

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub fn decode_gzip(body: &[u8]) -> Vec<u8> {
    let mut decoder = flate2::read::GzDecoder::new(body);
    let mut out = Vec::new();
    let _ = decoder.read_to_end(&mut out);
    out
}

pub fn is_gzip_header(headers: &HashMap<String, String>) -> bool {
    headers.get("content-encoding").map(|v| v.to_ascii_lowercase().contains("gzip")).unwrap_or(false)
}
use std::sync::{Arc, Mutex};
use std::thread;

pub const BASE_REPLY: &str = "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"SUMMARY_MARKER concise recap\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":12}}";

pub fn sse_frame(v: Value) -> String {
    format!("data: {}\n\n", v)
}

pub fn text_frame(text: &str, finish: Option<&str>) -> String {
    sse_frame(json!({"choices": [{"delta": {"content": text}, "finish_reason": finish}]}))
}

pub fn usage_frame(prompt: u64, completion: u64) -> String {
    sse_frame(json!({"choices": [], "usage": {"prompt_tokens": prompt, "completion_tokens": completion}}))
}

pub fn tool_frame(index: usize, id: Option<&str>, name: Option<&str>, args: Option<&str>, finish: Option<&str>) -> String {
    let mut function = serde_json::Map::new();
    if let Some(n) = name {
        function.insert("name".into(), json!(n));
    }
    if let Some(a) = args {
        function.insert("arguments".into(), json!(a));
    }
    let mut delta = serde_json::Map::new();
    delta.insert("tool_calls".into(), json!([{
        "index": index,
        "id": id,
        "type": "function",
        "function": Value::Object(function)
    }]));
    sse_frame(json!({"choices": [{"delta": Value::Object(delta), "finish_reason": finish}]}))
}

pub fn sse_response(frames: &[String]) -> String {
    let body = format!("{}data: [DONE]\n\n", frames.join(""));
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    )
}

pub fn http_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status, body.len(), body
    )
}

pub fn json_response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    )
}

pub enum Reply {
    Raw(String),
    Delay(Duration, String),
    Trickle(Duration, Vec<String>),
}

impl Reply {
    pub fn sse(frames: &[String]) -> Self {
        Reply::Raw(sse_response(frames))
    }
    pub fn status(code: &str, body: &str) -> Self {
        Reply::Raw(http_response(code, body))
    }
    pub fn json(body: &str) -> Self {
        Reply::Raw(json_response(body))
    }
}

fn trickle_wait(stream: &std::net::TcpStream, wait: Duration) -> bool {
    stream.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
    let deadline = Instant::now() + wait;
    let mut buf = [0u8; 1];
    while Instant::now() < deadline {
        match stream.peek(&mut buf) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {}
            Err(_) => return false,
        }
    }
    true
}

pub struct FakeServer {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Value>>>,
    pub header_log: Arc<Mutex<Vec<HashMap<String, String>>>>,
    pub reject_gzip: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    pub handle: Option<thread::JoinHandle<()>>,
}

impl FakeServer {
    pub fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let headers = Arc::new(Mutex::new(Vec::new()));
        let reject_gzip = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let hdrs = headers.clone();
        let reject_thread = reject_gzip.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            let mut iter = replies.into_iter();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            if stop_thread.load(Ordering::Relaxed) || Instant::now() > deadline {
                                return;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut path = String::new();
                let mut content_length = 0usize;
                let mut seen = HashMap::new();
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
                    if let Some((k, v)) = line.split_once(':') {
                        let key = k.trim().to_ascii_lowercase();
                        let value = v.trim().to_string();
                        if key == "content-length" {
                            content_length = value.parse().unwrap_or(0);
                        }
                        seen.insert(key, value);
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                if path.starts_with("/models") {
                    let _ = stream.write_all(json_response(r#"{"data":[]}"#).as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                hdrs.lock().unwrap().push(seen.clone());
                if reject_thread.load(Ordering::Relaxed) && is_gzip_header(&seen) {
                    let _ = stream.write_all(http_response("415 Unsupported Media Type", "gzip not supported").as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                let body = if is_gzip_header(&seen) { decode_gzip(&body) } else { body };
                let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let is_summary = parsed["stream"] == false;
                reqs.lock().unwrap().push(parsed);
                let reply = if is_summary {
                    Reply::Raw(json_response(BASE_REPLY))
                } else {
                    iter.next().unwrap_or_else(|| Reply::Raw(http_response("500 Internal Server Error", "no more replies")))
                };
                match reply {
                    Reply::Raw(resp) => {
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Reply::Delay(wait, resp) => {
                        thread::sleep(wait);
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Reply::Trickle(wait, frames) => {
                        let body = format!("{}data: [DONE]\n\n", frames.join(""));
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        if stream.write_all(headers.as_bytes()).is_err() || stream.flush().is_err() {
                            continue;
                        }
                        for (i, frame) in frames.iter().enumerate() {
                            if i > 0 && !trickle_wait(&stream, wait) {
                                break;
                            }
                            if stream.write_all(frame.as_bytes()).is_err() || stream.flush().is_err() {
                                break;
                            }
                        }
                        if trickle_wait(&stream, Duration::from_millis(50)) {
                            let _ = stream.write_all(b"data: [DONE]\n\n");
                            let _ = stream.flush();
                        }
                    }
                }
            }
        });
        Self { url, requests, header_log: headers, reject_gzip, stop, handle: Some(handle) }
    }

    pub fn headers(&self) -> Vec<HashMap<String, String>> {
        self.header_log.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }

    pub fn stream_requests(&self) -> Vec<Value> {
        self.requests().into_iter().filter(|r| r["stream"] == true).collect()
    }

    pub fn summary_requests(&self) -> Vec<Value> {
        self.requests().into_iter().filter(|r| r["stream"] == false).collect()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct Sandbox {
    pub root: PathBuf,
    pub state: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let state = root.join("state");
    fs::create_dir_all(state.join("sessions")).unwrap();
    Sandbox { root, state }
}

pub fn config(url: &str, cap: usize) -> Config {
    Config {
        permission_mode: ordust::PermissionMode::Yolo,
        base_url: url.into(),
        api_key: "test-key".into(),
        model: "fake-model".into(),
        provider: None,
        tool_output_cap: 4096,
        max_session_tokens: 250_000,
        system_prompt: String::new(),
        context_cap: cap,
        context_cap_explicit: true,
        max_turns: ordust::DEFAULT_MAX_TURNS,
        headers: HashMap::new(),
        max_retries: 3,
        retry_base_ms: 10,
        request_timeout_s: 30,
        acceptance_timeout_s: 600,
        credential: std::sync::Arc::new(std::sync::Mutex::new(None)),
        worktree_root: PathBuf::from("/tmp/ordust-scratch/worktrees"),
        editor_cmd: None,
        notifications: true,
        pricing: HashMap::new(),
        fallback_models: Vec::new(),
        max_cost_usd: None,
    }
}

pub fn msg(role: &str, content: Option<&str>) -> Message {
    Message {
        role: role.into(),
        content: content.map(str::to_string),
        tool_calls: None,
        tool_call_id: None,
        name: None,
        reasoning: None, images: None,
    }
}

pub fn agent(id: &str, name: &str, root: &Path, state: &Path) -> Agent {
    Agent {
        id: id.into(),
        name: name.into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: root.display().to_string(),
        status: "idle".into(),
        session_file: state.join("sessions").join(format!("{}.jsonl", id)).display().to_string(),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0,
        profile: "angel".into(), parent_notified: false,
    }
}

pub fn state_with(root: &Path, state: &Path) -> State {
    State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: root.display().to_string(), system_prompt: None, acceptance_cmd: None, verify: None }],
        agents: vec![agent("a1", "root", root, state)],
    }
}

pub fn runtime(url: &str, s: State, state_dir: &Path, cap: usize) -> Arc<Runtime> {
    Arc::new(Runtime {
        state: Mutex::new(s), config: config(url, cap), state_dir: state_dir.to_path_buf(),
        events: None, asks: Mutex::new(HashMap::new()), ask_condvar: std::sync::Condvar::new(),
        cancels: Mutex::new(HashMap::new()), active: Mutex::new(std::collections::HashSet::new()),
        active_condvar: std::sync::Condvar::new(),
        owned_agents: Mutex::new(std::collections::HashSet::new()),
    })
}

#[derive(Default)]
pub struct VecSink(pub Vec<EngineEvent>);

impl EventSink for VecSink {
    fn emit(&mut self, event: EngineEvent) {
        self.0.push(event);
    }
}

pub fn assert_no_orphans(messages: &[Value]) {
    let mut pending: Vec<String> = Vec::new();
    for m in messages {
        match m["role"].as_str().unwrap_or("") {
            "assistant" => {
                assert!(pending.is_empty(), "orphan tool call(s) left: {:?}", pending);
                if let Some(calls) = m["tool_calls"].as_array() {
                    for c in calls {
                        pending.push(c["id"].as_str().unwrap().to_string());
                    }
                }
            }
            "tool" => {
                let id = m["tool_call_id"].as_str().unwrap();
                assert!(pending.contains(&id.to_string()), "orphan tool result {}", id);
                pending.retain(|p| p != id);
            }
            _ => assert!(pending.is_empty(), "orphan tool call(s) left: {:?}", pending),
        }
    }
    assert!(pending.is_empty(), "orphan tool call(s) left: {:?}", pending);
}

pub fn run_cli(url: &str, args: &[&str], stdin_data: &str) -> (bool, String, String) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let state = sandbox(&format!("cli-state-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .env("ORDUST_CONFIG", state.root.join("no-config.json"))
        .env("OPENAI_BASE_URL", url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", &state.state)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin_data.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

