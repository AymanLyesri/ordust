use ordust::config::{resolve, CliOverrides};
use ordust::{run_agent_turn, Credential};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("state/sessions")).unwrap();
    Sandbox(root)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

fn raw_response(code: u16, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        code,
        if code == 200 { "OK" } else { "Error" },
        content_type,
        body.len(),
        body
    )
}

fn sse_reply(text: &str) -> String {
    let body = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"content": text}, "finish_reason": "stop"}]})
    );
    raw_response(200, "text/event-stream", &body)
}

#[derive(Clone, Debug)]
struct Captured {
    path: String,
    headers: HashMap<String, String>,
    body: Value,
}

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<Captured>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn start(token_replies: Vec<String>, chat_replies: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let token_replies = Arc::new(Mutex::new(VecDeque::from(token_replies)));
        let chat_replies = Arc::new(Mutex::new(VecDeque::from(chat_replies)));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let tokens = token_replies.clone();
        let chats = chat_replies.clone();
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if stop_thread.load(Ordering::Relaxed) || Instant::now() > deadline {
                                return;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut path = String::new();
                let mut headers = HashMap::new();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    let line = line.trim_end_matches(['\r', '\n']);
                    if path.is_empty() {
                        path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    } else if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                let body = if crate::common::is_gzip_header(&headers) { crate::common::decode_gzip(&body) } else { body };
                if path.starts_with("/models") {
                    let resp = raw_response(200, "application/json", r#"{"data":[]}"#);
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let is_token = path.ends_with("/auth/device/token");
                let reply = if is_token {
                    tokens.lock().unwrap().pop_front()
                } else {
                    chats.lock().unwrap().pop_front()
                }.unwrap_or_else(|| raw_response(500, "text/plain", "no more replies"));
                reqs.lock().unwrap().push(Captured { path, headers, body: parsed });
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();
            }
        });
        Self { url, requests, stop, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<Captured> {
        self.requests.lock().unwrap().clone()
    }

    fn token_requests(&self) -> Vec<Captured> {
        self.requests().into_iter().filter(|r| r.path.ends_with("/auth/device/token")).collect()
    }

    fn chat_requests(&self) -> Vec<Captured> {
        self.requests().into_iter().filter(|r| !r.path.ends_with("/auth/device/token")).collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn credential_file(path: &Path, server: &str, access: &str, refresh: &str, expires: u64, org: &str) {
    fs::write(path, serde_json::to_string_pretty(&json!({
        "type": "oauth",
        "server": server,
        "access": access,
        "refresh": refresh,
        "expires": expires,
        "accountID": "acct-1",
        "email": "user@example.com",
        "orgID": org,
        "orgName": "Org One"
    })).unwrap()).unwrap();
}

fn config_file(path: &Path, credential: &Path, extra: Value) {
    let mut obj = json!({
        "model": "fake-model",
        "credential_file": credential.display().to_string()
    });
    if let Value::Object(map) = extra {
        for (k, v) in map {
            obj[k] = v;
        }
    }
    fs::write(path, serde_json::to_string_pretty(&obj).unwrap()).unwrap();
}

fn run_turn(config: &ordust::Config, state_dir: &Path) -> Result<String, String> {
    let root = state_dir.parent().unwrap();
    let state = ordust::State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace { id: "w1".into(), name: "proj".into(), path: root.display().to_string(), system_prompt: None }],
        agents: vec![ordust::Agent {
            id: "a1".into(), name: "root".into(), parent_id: None, workspace: "w1".into(),
            cwd: root.display().to_string(), status: "idle".into(),
            session_file: state_dir.join("sessions/a1.jsonl").display().to_string(),
            created: 1, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(), pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false, ..Default::default()
        }], ..Default::default()
    };
    let rt = Arc::new(ordust::Runtime {
        state: Mutex::new(state),
        config: config.clone(),
        state_dir: state_dir.to_path_buf(),
        events: None,
        asks: Mutex::new(HashMap::new()),
        ask_condvar: std::sync::Condvar::new(),
        cancels: Mutex::new(HashMap::new()),
        active: Mutex::new(std::collections::HashSet::new()),
        active_condvar: std::sync::Condvar::new(),
        owned_agents: Mutex::new(std::collections::HashSet::new()),
    });
    let agent = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = CollectSink(Vec::new());
    let result = run_agent_turn(&rt, &agent, "hello", &mut sink);
    if result.is_ok() {
        assert_eq!(sink.0, vec![ordust::EngineEvent::Status("working".into()),
            ordust::EngineEvent::UserPrompt("hello".into()),
            ordust::EngineEvent::Phase(ordust::Phase::Sending),
            ordust::EngineEvent::Phase(ordust::Phase::Sent),
            ordust::EngineEvent::Phase(ordust::Phase::Thinking),
            ordust::EngineEvent::Phase(ordust::Phase::Replying),
            ordust::EngineEvent::TextDelta("OK".into()),
            ordust::EngineEvent::Phase(ordust::Phase::Done),
            ordust::EngineEvent::Status("done".into()),
            ordust::EngineEvent::Done("OK".into())]);
    }
    result
}

struct CollectSink(Vec<ordust::EngineEvent>);
impl ordust::EventSink for CollectSink {
    fn emit(&mut self, event: ordust::EngineEvent) {
        self.0.push(event);
    }
}

#[test]
fn credential_file_supplies_api_key_and_headers() {
    let sb = sandbox("cred-basic");
    let token = Server::start(vec![], vec![]);
    let chat = Server::start(vec![], vec![sse_reply("OK"), sse_reply("OK")]);
    let cred_path = sb.0.join("credential.json");
    credential_file(&cred_path, &token.url, "st_old", "r_old", now_ms() + 3_600_000, "org-42");
    let cfg_path = sb.0.join("config.json");
    config_file(&cfg_path, &cred_path, json!({"api_key": "ignored-key"}));
    let env = env_map(&[("ORDUST_CONFIG", cfg_path.display().to_string().as_str()),
        ("HOME", sb.0.display().to_string().as_str())]);
    let mut resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.api_key, "st_old");
    assert!(resolved.config.headers.is_empty());
    resolved.config.base_url = chat.url.clone();
    assert_eq!(run_turn(&resolved.config, &sb.0.join("state")).unwrap(), "OK");
    let reqs = chat.chat_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].headers.get("authorization").map(String::as_str), Some("Bearer st_old"));
    assert_eq!(reqs[0].headers.get("x-org-id").map(String::as_str), Some("org-42"));
    assert_eq!(reqs[0].headers.get("x-opencode-session").map(String::as_str), Some("ordust"));
    assert!(token.token_requests().is_empty());

    config_file(&cfg_path, &cred_path, json!({
        "api_key": "ignored-key",
        "headers": {"x-org-id": "org-config", "x-opencode-session": "sess-config"}
    }));
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.api_key, "st_old");
    assert_eq!(resolved.config.headers.get("x-org-id").map(String::as_str), Some("org-config"));
    assert_eq!(resolved.config.headers.get("x-opencode-session").map(String::as_str), Some("sess-config"));

    let static_cfg = sb.0.join("static.json");
    fs::write(&static_cfg, json!({"api_key": "static-key", "model": "fake-model"}).to_string()).unwrap();
    let env_static = env_map(&[("ORDUST_CONFIG", static_cfg.display().to_string().as_str())]);
    let mut resolved = resolve(CliOverrides::default(), &env_static).unwrap();
    assert!(resolved.config.credential.lock().unwrap().is_none());
    assert_eq!(resolved.config.api_key, "static-key");
    assert!(resolved.config.headers.is_empty());
    resolved.config.base_url = chat.url.clone();
    assert_eq!(run_turn(&resolved.config, &sb.0.join("state")).unwrap(), "OK");
    let reqs = chat.chat_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].headers.get("authorization").map(String::as_str), Some("Bearer static-key"));
    assert_eq!(reqs[1].headers.get("x-org-id"), None);
    assert_eq!(reqs[1].headers.get("x-opencode-session"), None);
}

#[test]
fn expired_credential_refreshes_and_rewrites_file_atomically() {
    let sb = sandbox("cred-expired");
    let token = Server::start(vec![raw_response(200, "application/json",
        &json!({"access_token": "st_new", "refresh_token": "r_new", "expires_in": 3600, "org_id": "org-new"}).to_string())], vec![]);
    let chat = Server::start(vec![], vec![sse_reply("OK")]);
    let cred_path = sb.0.join("credential.json");
    credential_file(&cred_path, &token.url, "st_old", "r_old", now_ms().saturating_sub(1000), "org-42");
    let cfg_path = sb.0.join("config.json");
    config_file(&cfg_path, &cred_path, json!({}));
    let env = env_map(&[("ORDUST_CONFIG", cfg_path.display().to_string().as_str())]);
    let mut resolved = resolve(CliOverrides::default(), &env).unwrap();
    resolved.config.base_url = chat.url.clone();
    assert_eq!(run_turn(&resolved.config, &sb.0.join("state")).unwrap(), "OK");

    let tokens = token.token_requests();
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].body, json!({"grant_type": "refresh_token", "refresh_token": "r_old", "client_id": "opencode-console-cli"}));
    let chats = chat.chat_requests();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].headers.get("authorization").map(String::as_str), Some("Bearer st_new"));
    assert_eq!(chats[0].headers.get("x-org-id").map(String::as_str), Some("org-new"));

    let saved: Value = serde_json::from_str(&fs::read_to_string(&cred_path).unwrap()).unwrap();
    assert_eq!(saved["type"], "oauth");
    assert_eq!(saved["server"], token.url);
    assert_eq!(saved["access"], "st_new");
    assert_eq!(saved["refresh"], "r_new");
    assert_eq!(saved["orgID"], "org-new");
    assert_eq!(saved["accountID"], "acct-1");
    assert_eq!(saved["email"], "user@example.com");
    assert_eq!(saved["orgName"], "Org One");
    assert!(saved["expires"].as_u64().unwrap() >= now_ms() + 3_500_000);
    assert_eq!(fs::read_dir(&sb.0).unwrap().filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains("tmp")).count(), 0);
}

#[test]
fn chat_401_refreshes_once_and_retries_with_new_access() {
    let sb = sandbox("cred-401");
    let token = Server::start(vec![raw_response(200, "application/json",
        &json!({"access_token": "st_retry", "refresh_token": "r_retry", "expires_in": 3600}).to_string())], vec![]);
    let chat = Server::start(vec![], vec![
        raw_response(401, "application/json", "{\"error\":\"unauthorized\"}"),
        sse_reply("OK"),
    ]);
    let cred_path = sb.0.join("credential.json");
    credential_file(&cred_path, &token.url, "st_old", "r_old", now_ms() + 3_600_000, "org-42");
    let cfg_path = sb.0.join("config.json");
    config_file(&cfg_path, &cred_path, json!({}));
    let env = env_map(&[("ORDUST_CONFIG", cfg_path.display().to_string().as_str())]);
    let mut resolved = resolve(CliOverrides::default(), &env).unwrap();
    resolved.config.base_url = chat.url.clone();
    assert_eq!(run_turn(&resolved.config, &sb.0.join("state")).unwrap(), "OK");
    assert_eq!(token.token_requests().len(), 1);
    let chats = chat.chat_requests();
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].headers.get("authorization").map(String::as_str), Some("Bearer st_old"));
    assert_eq!(chats[1].headers.get("authorization").map(String::as_str), Some("Bearer st_retry"));
    let saved: Value = serde_json::from_str(&fs::read_to_string(&cred_path).unwrap()).unwrap();
    assert_eq!(saved["access"], "st_retry");
    assert_eq!(saved["refresh"], "r_retry");
    assert_eq!(saved["orgID"], "org-42");
}

#[test]
fn refresh_failure_and_persistent_401_report_clear_errors_without_looping() {
    let sb = sandbox("cred-fail");
    let token = Server::start(vec![
        raw_response(400, "application/json", "{\"error\":\"invalid_grant\"}"),
        raw_response(200, "application/json",
            &json!({"access_token": "st_second", "refresh_token": "r_second", "expires_in": 3600}).to_string()),
    ], vec![]);
    let chat = Server::start(vec![], vec![
        raw_response(401, "application/json", "{\"error\":\"unauthorized\"}"),
        raw_response(401, "application/json", "{\"error\":\"still unauthorized\"}"),
        raw_response(401, "application/json", "{\"error\":\"unauthorized\"}"),
        raw_response(401, "application/json", "{\"error\":\"still unauthorized\"}"),
    ]);
    let cred_path = sb.0.join("credential.json");
    credential_file(&cred_path, &token.url, "st_old", "r_old", now_ms() + 3_600_000, "org-42");
    let original = fs::read_to_string(&cred_path).unwrap();
    let cfg_path = sb.0.join("config.json");
    config_file(&cfg_path, &cred_path, json!({}));
    let env = env_map(&[("ORDUST_CONFIG", cfg_path.display().to_string().as_str())]);
    let mut resolved = resolve(CliOverrides::default(), &env).unwrap();
    resolved.config.base_url = chat.url.clone();

    let err = run_turn(&resolved.config, &sb.0.join("state")).unwrap_err();
    assert!(err.contains("invalid_grant") && err.contains("npx @opencode/console login"), "{}", err);
    assert_eq!(chat.chat_requests().len(), 1);
    assert_eq!(token.token_requests().len(), 1);
    assert_eq!(fs::read_to_string(&cred_path).unwrap(), original);

    let err = run_turn(&resolved.config, &sb.0.join("state")).unwrap_err();
    assert!(err.contains("HTTP 401") && err.contains("credential refresh"), "{}", err);
    assert_eq!(chat.chat_requests().len(), 3);
    assert_eq!(token.token_requests().len(), 2);
}

#[test]
fn missing_and_invalid_credential_files_fail_before_window() {
    let sb = sandbox("cred-invalid");
    let cfg_path = sb.0.join("config.json");
    let missing = sb.0.join("missing.json");
    let env = env_map(&[("ORDUST_CONFIG", cfg_path.display().to_string().as_str())]);
    config_file(&cfg_path, &missing, json!({}));
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("credential") && err.contains(&missing.display().to_string()), "{}", err);

    let bad = sb.0.join("bad.json");
    fs::write(&bad, "{not json").unwrap();
    config_file(&cfg_path, &bad, json!({}));
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("credential") && err.contains(&bad.display().to_string()), "{}", err);

    for (field, value) in [
        ("type", json!("api_key")),
        ("server", json!("")),
        ("access", json!(null)),
        ("refresh", json!("")),
        ("expires", json!("tomorrow")),
    ] {
        let mut obj = json!({"type": "oauth", "server": "https://x", "access": "a", "refresh": "r", "expires": now_ms() + 1000});
        obj[field] = value;
        fs::write(&bad, obj.to_string()).unwrap();
        let err = resolve(CliOverrides::default(), &env).unwrap_err();
        assert!(err.contains(field) && err.contains(&bad.display().to_string()), "{}: {}", field, err);
    }

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .env("ORDUST_CONFIG", &cfg_path)
        .arg("gui")
        .output().unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("credential") && stderr.contains(&bad.display().to_string()), "{}", stderr);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\x1b[?1049h"));

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .env("ORDUST_CONFIG", &cfg_path)
        .arg("run")
        .stdin(std::process::Stdio::null())
        .output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("credential"));
}

#[test]
fn tilde_expanding_credential_file_resolves_against_home() {
    let sb = sandbox("cred-tilde");
    let home = sb.0.join("home");
    fs::create_dir_all(&home).unwrap();
    let cred_path = home.join("credential.json");
    credential_file(&cred_path, "https://token.example", "st_home", "r_home", now_ms() + 3_600_000, "org-home");
    let cfg_path = sb.0.join("config.json");
    fs::write(&cfg_path, json!({
        "model": "fake-model", "credential_file": "~/credential.json"
    }).to_string()).unwrap();
    let env = env_map(&[
        ("ORDUST_CONFIG", cfg_path.display().to_string().as_str()),
        ("HOME", home.display().to_string().as_str()),
    ]);
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.api_key, "st_home");
    assert_eq!(resolved.config.credential.lock().unwrap().as_ref().unwrap().org_id(), Some("org-home"));
    assert!(Credential::from_file(&cred_path).is_ok());
}
