use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

fn raw_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status, body.len(), body
    )
}

struct FakeServer {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    headers: Arc<Mutex<Vec<HashMap<String, String>>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl FakeServer {
    fn start(responses: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let headers = Arc::new(Mutex::new(Vec::new()));
        let reqs = requests.clone();
        let hdrs = headers.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            let mut iter = responses.into_iter();
            loop {
                let deadline = Instant::now() + Duration::from_secs(20);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            if stop_thread.load(Ordering::Relaxed) || Instant::now() > deadline {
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
                        seen.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                let body = if crate::common::is_gzip_header(&seen) { crate::common::decode_gzip(&body) } else { body };
                if path.starts_with("/models") {
                    let resp = "{\"data\":[]}";
                    let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp).as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                hdrs.lock().unwrap().push(seen);
                let parsed = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                let is_summary = parsed["stream"] == false;
                reqs.lock().unwrap().push(parsed);
                let resp = if is_summary {
                    let s = "{\"choices\":[{\"message\":{\"content\":\"SUMMARY\"}}]}";
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", s.len(), s)
                } else {
                    match iter.next() {
                        Some(r) => r,
                        None => {
                            stop_thread.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        Self { url, requests, headers, stop, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }

    fn headers(&self) -> Vec<HashMap<String, String>> {
        self.headers.lock().unwrap().clone()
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

struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

static CLI_SEQ: AtomicU64 = AtomicU64::new(0);

fn run_cli(url: &str, args: &[&str], stdin_data: &str) -> Output {
    let state = scratch_dir(&format!("loop-state-{}", CLI_SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .env("ORDUST_CONFIG", state.join("no-config.json"))
        .env("OPENAI_BASE_URL", url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", &state)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin_data.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let _ = fs::remove_dir_all(&state);
    Output {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn streamed_text_answer() {
    let server = FakeServer::start(vec![sse_response(&[
        text_frame("Hello ", None),
        text_frame("ordust", Some("stop")),
    ])]);
    let dir = scratch_dir("sys-prompt");
    let sp = dir.join("system.txt");
    fs::write(&sp, "SYSTEM_MARKER").unwrap();
    let out = run_cli(&server.url, &["--system-prompt-file", sp.to_str().unwrap()], "write something nice\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "Hello ordust");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert_eq!(req["model"], "deepseek-v4.1-flash");
    assert_eq!(req["stream"], true);
    assert_eq!(req["messages"][0]["role"], "system");
    let sys = req["messages"][0]["content"].as_str().unwrap();
    assert!(sys.starts_with("## Environment\n"), "{}", &sys[..sys.len().min(120)]);
    assert!(sys.find("SYSTEM_MARKER").unwrap() > sys.find("source: assets/SYSTEM.md").unwrap());
    assert!(sys.find("## Tool use policy").unwrap() < sys.find("## Orchestration").unwrap());
    assert_eq!(req["messages"].as_array().unwrap().last().unwrap()["content"], "write something nice\n");
    let _ = fs::remove_dir_all(&dir);
    let tools = req["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 8);
    assert!(tools.iter().any(|t| t["function"]["name"] == "ask_user"));
    let hdrs = server.headers();
    assert_eq!(hdrs.len(), 1);
    assert_eq!(hdrs[0].get("authorization").map(String::as_str), Some("Bearer test-key"));
    assert_eq!(hdrs[0].get("content-type").map(String::as_str), Some("application/json"));
}

#[test]
fn tool_loop_write_then_bash_read() {
    let dir = scratch_dir("tool-loop");
    let file = dir.join("note.txt");
    let content = "alpha from tool";
    let write_args = json!({"path": file.display().to_string(), "content": content}).to_string();
    let bash_args = json!({"command": format!("cat {}", file.display())}).to_string();
    let server = FakeServer::start(vec![
        sse_response(&[tool_frame(0, Some("call_1"), Some("write"), Some(&write_args), Some("tool_calls"))]),
        sse_response(&[tool_frame(0, Some("call_2"), Some("bash"), Some(&bash_args), Some("tool_calls"))]),
        sse_response(&[text_frame("done: ", None), text_frame(content, Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &[], "create a note and read it\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, format!("done: {}", content));
    assert_eq!(fs::read_to_string(&file).unwrap(), content);
    assert!(out.stderr.contains("write"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("bash"), "stderr: {}", out.stderr);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    let second = reqs[1]["messages"].as_array().unwrap();
    let tool_msgs: Vec<_> = second.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(tool_msgs.len(), 1);
    assert_eq!(tool_msgs[0]["tool_call_id"], "call_1");
    let third = reqs[2]["messages"].as_array().unwrap();
    let tool_msgs: Vec<_> = third.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(tool_msgs.len(), 2);
    assert!(tool_msgs[1]["content"].as_str().unwrap().contains(content));
    let _ = fs::remove_dir_all(&dir);
}

fn assert_no_orphans(messages: &[Value]) {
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

#[test]
fn context_cap_drops_oldest_turns() {
    let mut responses = Vec::new();
    for i in 0..6 {
        let args = json!({"command": format!("echo MARKER{}_{}", i, "x".repeat(60))}).to_string();
        responses.push(sse_response(&[tool_frame(0, Some(&format!("call_{}", i)), Some("bash"), Some(&args), Some("tool_calls"))]));
    }
    responses.push(sse_response(&[text_frame("finished", Some("stop"))]));
    let dir = scratch_dir("context-cap");
    let sp = dir.join("system.txt");
    fs::write(&sp, "SYSTEM_MARKER").unwrap();
    let server = FakeServer::start(responses);
    let out = run_cli(&server.url, &["--context-cap", "60", "--system-prompt-file", sp.to_str().unwrap()], "go\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "finished");
    let all = server.requests();
    let reqs: Vec<Value> = all.iter().filter(|r| r["stream"] == true).cloned().collect();
    assert_eq!(reqs.len(), 7);
    assert!(all.iter().any(|r| r["stream"] == false), "expected a summary call");
    let first = reqs[0]["messages"].as_array().unwrap();
    let last = reqs[6]["messages"].as_array().unwrap();
    assert_eq!(first[0]["role"], "system");
    assert_eq!(last[0]["role"], "system");
    let sys = last[0]["content"].as_str().unwrap();
    assert!(sys.starts_with("## Environment\n"), "{}", &sys[..sys.len().min(120)]);
    assert!(sys.find("SYSTEM_MARKER").unwrap() > sys.find("source: assets/SYSTEM.md").unwrap());
    assert!(sys.find("## Tool use policy").unwrap() < sys.find("## Orchestration").unwrap());
    let _ = fs::remove_dir_all(&dir);
    let last_json = reqs[6].to_string();
    assert!(last_json.contains("MARKER5"), "newest turn missing from last request");
    assert!(!last_json.contains("MARKER0") && !last_json.contains("MARKER1"), "oldest turns not compacted");
    assert!(last_json.contains("SUMMARY"), "expected summary message");
    assert!(last.len() <= first.len() + 2, "context grew unbounded: first={} last={}", first.len(), last.len());
    for req in &all {
        assert_no_orphans(req["messages"].as_array().unwrap());
    }
}

#[test]
fn error_http_500() {
    let replies = vec![raw_response("500 Internal Server Error", "server exploded"); 4];
    let server = FakeServer::start(replies);
    let out = run_cli(&server.url, &["--retry-base-ms", "10"], "hello\n");
    assert!(!out.ok, "expected nonzero exit");
    assert!(out.stderr.contains("500"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("server exploded"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("retries"), "stderr: {}", out.stderr);
}

#[test]
fn error_truncated_sse() {
    let body = text_frame("partial", None);
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    );
    let server = FakeServer::start(vec![resp]);
    let out = run_cli(&server.url, &[], "hello\n");
    assert!(!out.ok, "expected nonzero exit");
    assert!(out.stderr.contains("truncated") || out.stderr.contains("DONE"), "stderr: {}", out.stderr);
}

#[test]
fn max_turns_exceeded() {
    let mut responses = Vec::new();
    for i in 0..2 {
        let args = json!({"command": format!("echo turn{}", i)}).to_string();
        responses.push(sse_response(&[tool_frame(0, Some(&format!("call_{}", i)), Some("bash"), Some(&args), Some("tool_calls"))]));
    }
    let server = FakeServer::start(responses);
    let out = run_cli(&server.url, &["--max-turns", "2"], "loop forever\n");
    assert!(!out.ok, "expected nonzero exit");
    assert!(out.stderr.contains("max turns exceeded"), "stderr: {}", out.stderr);
}

#[test]
fn max_turns_default_allows_over_25_tool_iterations() {
    let mut responses = Vec::new();
    for i in 0..30 {
        let args = json!({"command": format!("echo turn{}", i)}).to_string();
        responses.push(sse_response(&[tool_frame(0, Some(&format!("call_{}", i)), Some("bash"), Some(&args), Some("tool_calls"))]));
    }
    responses.push(sse_response(&[text_frame("finished", Some("stop"))]));
    let server = FakeServer::start(responses);
    let out = run_cli(&server.url, &[], "long loop\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "finished");
    assert_eq!(server.requests().len(), 31);
}

#[test]
fn edit_tool_requires_exact_single_match() {
    let dir = scratch_dir("edit-tool");
    let file = dir.join("text.txt");
    fs::write(&file, "one two one\n").unwrap();
    let ambiguous = json!({"path": file.display().to_string(), "old": "one", "new": "X"}).to_string();
    let unique = json!({"path": file.display().to_string(), "old": "two", "new": "TWO"}).to_string();
    let server = FakeServer::start(vec![
        sse_response(&[tool_frame(0, Some("call_1"), Some("edit"), Some(&ambiguous), Some("tool_calls"))]),
        sse_response(&[tool_frame(0, Some("call_2"), Some("edit"), Some(&unique), Some("tool_calls"))]),
        sse_response(&[text_frame("ok", Some("stop"))]),
    ]);
    let out = run_cli(&server.url, &[], "edit the file\n");
    assert!(out.ok, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "ok");
    assert_eq!(fs::read_to_string(&file).unwrap(), "one TWO one\n");
    let reqs = server.requests();
    let tool1 = reqs[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap();
    assert!(tool1["content"].as_str().unwrap().contains("exactly 1 match"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_missing_api_key() {
    let dir = scratch_dir("loop-state-missing-key");
    let cfg = dir.join("config.json");
    fs::write(&cfg, "{}").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .env("ORDUST_CONFIG", &cfg)
        .env_remove("OPENAI_API_KEY")
        .env("ORDUST_MODEL", "fake-model")
        .env("ORDUST_STATE_DIR", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"hi\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert!(!out.status.success(), "expected nonzero exit");
    assert!(String::from_utf8_lossy(&out.stderr).contains("OPENAI_API_KEY"));
}

#[test]
fn configured_headers_sent_on_every_request() {
    let dir = scratch_dir("loop-headers");
    let cfg = dir.join("config.json");
    fs::write(&cfg, serde_json::json!({
        "api_key": "test-key",
        "model": "fake-model",
        "headers": {
            "x-org-id": "org-42",
            "x-opencode-session": "sess-7",
            "Authorization": "Bearer override"
        }
    }).to_string()).unwrap();
    let args = json!({"command": "echo hdr"}).to_string();
    let server = FakeServer::start(vec![
        sse_response(&[tool_frame(0, Some("call_1"), Some("bash"), Some(&args), Some("tool_calls"))]),
        sse_response(&[text_frame("ok", Some("stop"))]),
    ]);
    let state = dir.join("state");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("run")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ORDUST_MODEL")
        .env("ORDUST_CONFIG", &cfg)
        .env("OPENAI_BASE_URL", &server.url)
        .env("ORDUST_STATE_DIR", &state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ok");
    let hdrs = server.headers();
    assert_eq!(hdrs.len(), 2);
    for h in &hdrs {
        assert_eq!(h.get("authorization").map(String::as_str), Some("Bearer override"));
        assert_eq!(h.get("content-type").map(String::as_str), Some("application/json"));
        assert_eq!(h.get("x-org-id").map(String::as_str), Some("org-42"));
        assert_eq!(h.get("x-opencode-session").map(String::as_str), Some("sess-7"));
    }
    let _ = fs::remove_dir_all(&dir);
}