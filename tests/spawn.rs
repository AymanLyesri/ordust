use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn sse_frame(v: Value) -> String {
    format!("data: {}\n\n", v)
}

fn text_frame(text: &str, finish: Option<&str>) -> String {
    sse_frame(json!({"choices": [{"delta": {"content": text}, "finish_reason": finish}]}))
}

fn tool_frame(index: usize, id: Option<&str>, name: Option<&str>, args: Option<&str>, finish: Option<&str>) -> String {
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
    handle: Option<thread::JoinHandle<()>>,
}

impl FakeServer {
    fn start(responses: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs = requests.clone();
        let handle = thread::spawn(move || {
            for resp in responses {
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
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                break;
                }
            }
        });
        Self { url, requests, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn run_cli(url: &str, cwd: &Path, state_dir: &Path, args: &[&str], stdin_data: &str) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .current_dir(cwd)
        .env("OPENAI_BASE_URL", url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", state_dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin_data.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    Output {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn run_tree(state_dir: &Path) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("tree")
        .arg("--state-dir")
        .arg(state_dir)
        .output()
        .unwrap();
    Output {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

struct Sandbox {
    root: PathBuf,
    cwd: PathBuf,
    state: PathBuf,
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let cwd = root.join("cwd");
    let state = root.join("state");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&state).unwrap();
    Sandbox { root, cwd, state }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn load_state(state_dir: &Path) -> Value {
    let raw = fs::read_to_string(state_dir.join("state.json")).expect("state.json missing");
    serde_json::from_str(&raw).unwrap()
}

fn spawn_call(id: &str, name: &str, prompt: &str) -> String {
    let args = json!({"prompt": prompt, "name": name}).to_string();
    sse_response(&[tool_frame(0, Some(id), Some("spawn_agent"), Some(&args), Some("tool_calls"))])
}

fn last_tool_content(req: &Value) -> Vec<String> {
    req["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn spawn_agent_child_tool_and_answer() {
    let sb = sandbox("spawn-a");
    let server = FakeServer::start(vec![
        spawn_call("s1", "kid", "write note"),
        sse_response(&[tool_frame(0, Some("w1"), Some("write"), Some(&json!({"path": "child.txt", "content": "from-child"}).to_string()), Some("tool_calls"))]),
        sse_response(&[text_frame("CHILD_DONE", Some("stop"))]),
        sse_response(&[text_frame("PARENT_DONE", Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &[], "spawn a kid\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "PARENT_DONE");
    assert_eq!(fs::read_to_string(sb.cwd.join("child.txt")).unwrap(), "from-child");
    assert!(out.stderr.contains("spawn_agent"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("write"), "stderr: {}", out.stderr);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 4);
    let tools = reqs[0]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["function"]["name"] == "spawn_agent"));
    let results = last_tool_content(&reqs[3]);
    assert_eq!(results.len(), 1);
    assert!(results[0].contains("CHILD_DONE"), "tool result: {}", results[0]);
}

#[test]
fn state_records_workspace_and_agents() {
    let sb = sandbox("spawn-b");
    let server = FakeServer::start(vec![
        spawn_call("s1", "kid", "say hi"),
        sse_response(&[text_frame("CHILD_DONE", Some("stop"))]),
        sse_response(&[text_frame("ROOT_DONE", Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &["--name", "root-name"], "go\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    let state = load_state(&sb.state);
    let ws = state["workspaces"].as_array().unwrap();
    assert_eq!(ws.len(), 1);
    assert_eq!(ws[0]["name"], "cwd");
    assert_eq!(ws[0]["path"], sb.cwd.to_str().unwrap());
    let agents = state["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2);
    let root = &agents[0];
    let child = &agents[1];
    assert_eq!(root["name"], "root-name");
    assert!(root["parent_id"].is_null());
    assert_eq!(root["status"], "done");
    assert_eq!(root["cwd"], sb.cwd.to_str().unwrap());
    assert_eq!(root["workspace"], ws[0]["id"]);
    assert_eq!(child["name"], "kid");
    assert_eq!(child["parent_id"], root["id"]);
    assert_eq!(child["status"], "done");
    assert_eq!(child["workspace"], ws[0]["id"]);
    assert!(root["created"].as_u64().unwrap() <= child["created"].as_u64().unwrap());
    assert!(root["session_file"].as_str().unwrap().contains(&root["id"].as_str().unwrap()));
}

#[test]
fn child_cap_returns_tool_error() {
    let sb = sandbox("spawn-childcap");
    let mut responses = Vec::new();
    for i in 0..6 {
        responses.push(spawn_call(&format!("s{}", i), &format!("c{}", i), "hello"));
        if i < 5 {
            responses.push(sse_response(&[text_frame(&format!("CHILD{}", i), Some("stop"))]));
        }
    }
    responses.push(sse_response(&[text_frame("ALL_DONE", Some("stop"))]));
    let server = FakeServer::start(responses);
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &[], "spawn six\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "ALL_DONE");
    let reqs = server.requests();
    let results = last_tool_content(&reqs.last().unwrap());
    assert_eq!(results.len(), 6);
    assert!(results[4].contains("CHILD4"));
    assert!(results[5].contains("error") && results[5].contains("5"), "cap result: {}", results[5]);
    let state = load_state(&sb.state);
    assert_eq!(state["agents"].as_array().unwrap().len(), 6);
}

#[test]
fn depth_cap_returns_tool_error() {
    let sb = sandbox("spawn-depthcap");
    let server = FakeServer::start(vec![
        spawn_call("s1", "a", "spawn b"),
        spawn_call("s2", "b", "spawn c"),
        spawn_call("s3", "c", "spawn d"),
        spawn_call("s4", "d", "spawn e"),
        sse_response(&[text_frame("C_DONE", Some("stop"))]),
        sse_response(&[text_frame("B_DONE", Some("stop"))]),
        sse_response(&[text_frame("A_DONE", Some("stop"))]),
        sse_response(&[text_frame("ROOT_DONE", Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &[], "chain\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "ROOT_DONE");
    let state = load_state(&sb.state);
    let agents = state["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 4);
    assert!(!agents.iter().any(|a| a["name"] == "d"));
    let c = agents.iter().find(|a| a["name"] == "c").unwrap();
    let lines = fs::read_to_string(sb.state.join("sessions").join(format!("{}.jsonl", c["id"].as_str().unwrap()))).unwrap();
    assert!(lines.contains("max depth"), "expected depth error in c session: {}", lines);
}

#[test]
fn tree_prints_parent_then_children() {
    let sb = sandbox("spawn-tree");
    let server = FakeServer::start(vec![
        spawn_call("s1", "c1", "spawn g1"),
        spawn_call("s2", "g1", "answer"),
        sse_response(&[text_frame("G1_DONE", Some("stop"))]),
        sse_response(&[text_frame("C1_DONE", Some("stop"))]),
        spawn_call("s3", "c2", "answer"),
        sse_response(&[text_frame("C2_DONE", Some("stop"))]),
        sse_response(&[text_frame("ROOT_DONE", Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &["--name", "root-name"], "tree\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    let tree = run_tree(&sb.state);
    assert!(tree.ok, "stderr: {}", tree.stderr);
    let lines: Vec<&str> = tree.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "tree: {:?}", lines);
    let names: Vec<&str> = lines.iter().map(|l| l.trim().split_whitespace().next().unwrap()).collect();
    assert_eq!(names, vec!["root-name:01", "c1:01", "g1:01", "c2:01"]);
    for line in &lines {
        assert!(line.contains("done"), "missing status: {}", line);
        assert!(line.contains(sb.cwd.to_str().unwrap()), "missing cwd: {}", line);
    }
    assert!(lines[1].starts_with("  ") && lines[2].starts_with("    "), "indentation: {:?}", lines);
}

#[test]
fn sessions_written_per_agent() {
    let sb = sandbox("spawn-sessions");
    let server = FakeServer::start(vec![
        spawn_call("s1", "kid", "write note"),
        sse_response(&[tool_frame(0, Some("w1"), Some("write"), Some(&json!({"path": "note.txt", "content": "hello"}).to_string()), Some("tool_calls"))]),
        sse_response(&[text_frame("CHILD_DONE", Some("stop"))]),
        sse_response(&[text_frame("ROOT_DONE", Some("stop"))]),
    ]);
    let sp = sb.root.join("system.txt");
    fs::write(&sp, "SYSTEM_MARKER").unwrap();
    let out = run_cli(&server.url, &sb.cwd, &sb.state, &["--system-prompt-file", sp.to_str().unwrap()], "go\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    let state = load_state(&sb.state);
    let agents = state["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2);
    for agent in agents {
        let path = PathBuf::from(agent["session_file"].as_str().unwrap());
        assert_eq!(path, sb.state.join("sessions").join(format!("{}.jsonl", agent["id"].as_str().unwrap())));
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(!lines.is_empty());
        for line in &lines {
            let msgs: Value = serde_json::from_str(line).unwrap();
            let roles: Vec<&str> = msgs.as_array().unwrap().iter()
                .map(|m| m["role"].as_str().unwrap()).collect();
            assert!(roles.contains(&"system") && roles.contains(&"user") && roles.contains(&"assistant"));
        }
        assert!(text.contains("tool"), "no tool messages in {}", path.display());
    }
    let root_session = fs::read_to_string(sb.state.join("sessions").join(format!("{}.jsonl", agents[0]["id"].as_str().unwrap()))).unwrap();
    assert!(root_session.contains("spawn_agent"));
    let child_session = fs::read_to_string(sb.state.join("sessions").join(format!("{}.jsonl", agents[1]["id"].as_str().unwrap()))).unwrap();
    assert!(child_session.contains("CHILD_DONE"));
}