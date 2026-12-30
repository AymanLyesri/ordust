use crate::common;
use common::*;
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::gui::model::{status_bar_text, GuiState};
use ordust::{compact_history, estimate_cost, model_context_limit, model_context_limit_cancel, model_pricing, parse_context_length, parse_pricing_from_models, parse_pricing, Config, Engine, Pricing, CANCELLED, DEFAULT_CONTEXT_CAP};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

struct AuthPlan {
    first_models_status: u16,
    token_status: u16,
    token_body: String,
}

struct MetaServer {
    url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MetaServer {
    fn start(models_status: u16, models_body: String, chat_body: String) -> Self {
        Self::start_with_auth(models_status, models_body, chat_body, None)
    }

    fn start_refresh(models_body: String, token_status: u16, token_body: String) -> Self {
        Self::start_with_auth(200, models_body, BASE_REPLY.into(), Some(AuthPlan {
            first_models_status: 401,
            token_status,
            token_body,
        }))
    }

    fn start_with_auth(models_status: u16, models_body: String, chat_body: String, auth: Option<AuthPlan>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut models_hits = 0usize;
            loop {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if stop_flag.load(Ordering::Relaxed) || Instant::now() > deadline {
                                return;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut headers = HashMap::new();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        let key = k.trim().to_ascii_lowercase();
                        if key == "content-length" {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                        headers.insert(key, v.trim().to_string());
                    }
                }
                if content_length > 0 {
                    let mut body = vec![0u8; content_length];
                    let _ = reader.read_exact(&mut body);
                    if crate::common::is_gzip_header(&headers) {
                        body = crate::common::decode_gzip(&body);
                    }
                }
                recorded.lock().unwrap().push(Recorded { method, path: path.clone(), headers });
                let response = if path.starts_with("/models") {
                    let status = match &auth {
                        Some(plan) if models_hits == 0 => plan.first_models_status,
                        _ => models_status,
                    };
                    models_hits += 1;
                    format!("HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, models_body.len(), models_body)
                } else if path.ends_with("/auth/device/token") {
                    let (status, body) = match &auth {
                        Some(plan) => (plan.token_status, plan.token_body.as_str()),
                        None => (200, ""),
                    };
                    format!("HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, body.len(), body)
                } else {
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", chat_body.len(), chat_body)
                };
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        Self { url, requests, stop, handle: Some(handle) }
    }

    fn hits(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    fn model_hits(&self) -> Vec<Recorded> {
        self.hits().into_iter().filter(|h| h.path.starts_with("/models")).collect()
    }

    fn token_hits(&self) -> Vec<Recorded> {
        self.hits().into_iter().filter(|h| h.path.ends_with("/auth/device/token")).collect()
    }
}

impl Drop for MetaServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn cfg(url: &str, model: &str, cap: usize, explicit: bool) -> Config {
    let mut c = config(url, cap);
    c.model = model.into();
    c.context_cap_explicit = explicit;
    c.api_key = "super-secret-key".into();
    c
}

fn msg(role: &str, content: String) -> Message {
    Message { role: role.into(), content: Some(content), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None }
}

fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

#[test]
fn parse_context_length_supports_fields_shapes_and_prefixes() {
    for field in ["context_length", "context_window", "max_context_length", "max_context_tokens", "max_model_len", "context", "input_token_limit"] {
        let body = json!({"data": [{"id": "org/my-model", field: 128_000}]});
        assert_eq!(parse_context_length(&body, "my-model"), Some(128_000), "{}", field);
        assert_eq!(parse_context_length(&body, "org/my-model"), Some(128_000), "{}", field);
    }
    let nested = json!({"models": [
        {"name": "a", "top_provider": {"context_length": 200_000}},
        {"model": "b", "limits": {"context": "300000"}},
        {"id": "c", "limits": {"max_context": 400_000}},
        {"id": "d", "context_length": 0},
        {"id": "e", "context_length": "not-a-number"},
        {"id": "f", "context_length": -5}
    ]});
    assert_eq!(parse_context_length(&nested, "a"), Some(200_000));
    assert_eq!(parse_context_length(&nested, "b"), Some(300_000));
    assert_eq!(parse_context_length(&nested, "c"), Some(400_000));
    assert_eq!(parse_context_length(&nested, "d"), None);
    assert_eq!(parse_context_length(&nested, "e"), None);
    assert_eq!(parse_context_length(&nested, "f"), None);
    let root = json!([{"id": "vendor/z", "context_length": 1_000_000_000u64}]);
    assert_eq!(parse_context_length(&root, "z"), Some(1_000_000_000));
    assert_eq!(parse_context_length(&json!({"data": []}), "z"), None);
    let opencode = json!({"data": [{"id": "deepseek-v4.1-flash", "limit": {"context": 1_000_000, "output": 384_000}}]});
    assert_eq!(parse_context_length(&opencode, "deepseek-v4.1-flash"), Some(1_000_000));
}

#[test]
fn models_response_yields_pricing_context_and_cache_read_rates() {
    let body = json!({"data": [{
        "id": "deepseek-v4.1-flash",
        "limit": {"context": 1_000_000, "output": 384_000},
        "cost": {"text": {"input": {"price": 0.15, "cache": {"read": 0.003}}, "output": {"price": 0.6}}}
    }]});
    assert_eq!(parse_context_length(&body, "deepseek-v4.1-flash"), Some(1_000_000));
    let pricing = parse_pricing_from_models(&body, "deepseek-v4.1-flash").unwrap();
    assert_eq!(pricing, Pricing { input_per_mtok: 0.15, output_per_mtok: 0.6, cache_read_per_mtok: Some(0.003) });
    assert_eq!(estimate_cost(Some(&pricing), 1_000_000, 0, 1_000_000), Some(0.003));
    assert_eq!(estimate_cost(Some(&pricing), 1_000_000, 100_000, 400_000), Some(0.15 * 0.6 + 0.003 * 0.4 + 0.6 * 0.1));
    let flat = json!({"data": [{"id": "m", "cost": {"input": {"price": 0.15}, "output": {"price": 0.6}}}]});
    let flat_pricing = parse_pricing_from_models(&flat, "m").unwrap();
    assert_eq!(flat_pricing.cache_read_per_mtok, None);
    assert_eq!(estimate_cost(Some(&flat_pricing), 1_000_000, 0, 1_000_000), Some(0.15));
    assert!(parse_pricing_from_models(&json!({"data": []}), "m").is_none());
    let cfg_pricing = parse_pricing(Some(&json!({"m": {"input_per_mtok": 2.0, "output_per_mtok": 3.0, "cache_read_per_mtok": 0.5}})), "cfg").unwrap();
    assert_eq!(cfg_pricing["m"].cache_read_per_mtok, Some(0.5));
    assert_eq!(estimate_cost(cfg_pricing.get("m"), 1_000_000, 0, 1_000_000), Some(0.5));
    assert!(parse_pricing(Some(&json!({"m": {"input_per_mtok": 2.0, "output_per_mtok": 3.0, "cache_read_per_mtok": -1.0}})), "cfg").is_err());
}

#[test]
fn fetched_pricing_fills_status_bar_and_config_pricing_wins() {
    let body = json!({"data": [{
        "id": "deepseek-v4.1-flash",
        "limit": {"context": 1_000_000},
        "cost": {"text": {"input": {"price": 0.15, "cache": {"read": 0.003}}, "output": {"price": 0.6}}}
    }]}).to_string();
    let server = MetaServer::start(200, body, BASE_REPLY.into());
    let mut c = cfg(&server.url, "deepseek-v4.1-flash", DEFAULT_CONTEXT_CAP, false);
    assert_eq!(model_pricing(&c, "deepseek-v4.1-flash"), Some(Pricing {
        input_per_mtok: 0.15, output_per_mtok: 0.6, cache_read_per_mtok: Some(0.003),
    }));
    assert_eq!(server.model_hits().len(), 1);

    let sb = sandbox("ctx-fetched-pricing");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].model = Some("deepseek-v4.1-flash".into());
    state.agents[0].prompt_tokens = 1_000_000;
    state.agents[0].cached_tokens = 1_000_000;
    let mut view = GuiState::with_model(state.clone(), &sb.state, "deepseek-v4.1-flash", DEFAULT_CONTEXT_CAP);
    assert_eq!(status_bar_text(&view).matches("$—").count(), 1);
    view.refresh_context_cap(&c);
    assert_eq!(view.context_cap, 1_000_000);
    assert!(status_bar_text(&view).contains("$0.0030"), "{}", status_bar_text(&view));
    assert_eq!(view.session_cost(Some(&state.agents[0])), 0.003);

    c.pricing.insert("deepseek-v4.1-flash".into(), Pricing {
        input_per_mtok: 5.0, output_per_mtok: 10.0, cache_read_per_mtok: None,
    });
    view.refresh_context_cap(&c);
    assert!(status_bar_text(&view).contains("$5.0000"), "{}", status_bar_text(&view));
    assert_eq!(view.session_cost(Some(&state.agents[0])), 5.0);

    c.pricing.clear();
    view.pricing = c.pricing.clone();
    view.refresh_context_cap(&c);
    assert!(status_bar_text(&view).contains("$0.0030"), "{}", status_bar_text(&view));
}

#[test]
fn dynamic_fetch_uses_auth_headers_and_caches() {
    let server = MetaServer::start(200, json!({"data": [{"id": "m1", "context_length": 999_999}]}).to_string(), BASE_REPLY.into());
    let mut c = cfg(&server.url, "m1", 60_000, false);
    c.headers.insert("X-Custom".into(), "abc".into());
    assert_eq!(model_context_limit(&c, "m1"), 999_999);
    assert_eq!(model_context_limit(&c, "m1"), 999_999);
    let hits = server.model_hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].method, "GET");
    assert_eq!(hits[0].headers.get("authorization").map(String::as_str), Some("Bearer super-secret-key"));
    assert_eq!(hits[0].headers.get("x-custom").map(String::as_str), Some("abc"));
    assert_eq!(hits[0].headers.get("accept").map(String::as_str), Some("application/json"));
}

#[test]
fn dynamic_fetch_falls_back_silently_on_failures() {
    let cases = [
        (500, "internal error".to_string(), "m"),
        (200, "{not json".to_string(), "m"),
        (200, json!({"data": [{"id": "other", "context_length": 4000}]}).to_string(), "m"),
        (200, json!({"data": [{"id": "m"}]}).to_string(), "m"),
    ];
    for (status, body, model) in cases {
        let server = MetaServer::start(status, body, BASE_REPLY.into());
        let c = cfg(&server.url, model, 60_000, false);
        assert_eq!(model_context_limit(&c, model), DEFAULT_CONTEXT_CAP);
        assert_eq!(model_context_limit(&c, model), DEFAULT_CONTEXT_CAP);
        assert_eq!(server.model_hits().len(), 1);
    }
}

#[test]
fn explicit_cap_and_resolve_precedence_bypass_models_fetch() {
    let server = MetaServer::start(200, json!({"data": [{"id": "m", "context_length": 4000}]}).to_string(), BASE_REPLY.into());
    let c = cfg(&server.url, "m", 4321, true);
    assert_eq!(model_context_limit(&c, "m"), 4321);
    assert!(server.model_hits().is_empty());

    let sb = sandbox("ctx-resolve");
    let file = sb.root.join("config.json");
    fs::write(&file, json!({"api_key": "k", "model": "m", "base_url": server.url}).to_string()).unwrap();
    let env = env_map(&[("ORDUST_CONFIG", file.display().to_string().as_str()), ("HOME", sb.root.display().to_string().as_str())]);
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert!(!resolved.config.context_cap_explicit);
    assert_eq!(resolved.config.context_cap, DEFAULT_CONTEXT_CAP);
    assert_eq!(model_context_limit(&resolved.config, "m"), 4000);

    let overrides = parse_args(["--context-cap", "7777"].into_iter().map(str::to_string), true).unwrap().0;
    let flag = resolve(overrides, &env).unwrap();
    assert!(flag.config.context_cap_explicit);
    assert_eq!(flag.config.context_cap, 7777);

    fs::write(&file, json!({"api_key": "k", "model": "m", "base_url": server.url, "context_cap": 5555}).to_string()).unwrap();
    let from_file = resolve(CliOverrides::default(), &env).unwrap();
    assert!(from_file.config.context_cap_explicit);
    assert_eq!(from_file.config.context_cap, 5555);
}

#[test]
fn compaction_uses_dynamic_cap_not_fixed_default() {
    let mut history = vec![msg("system", "sys".into())];
    for i in 0..16 {
        history.push(msg("user", format!("question {} {}", i, "x".repeat(220))));
        history.push(msg("assistant", format!("answer {} {}", i, "y".repeat(220))));
    }
    let small = MetaServer::start(200, json!({"data": [{"id": "small", "context_length": 500}]}).to_string(), BASE_REPLY.into());
    let small_cfg = cfg(&small.url, "small", DEFAULT_CONTEXT_CAP, false);
    let (result, _, compacted) = compact_history(&small_cfg, "small", &history, &AtomicBool::new(false), 1.0).unwrap();
    assert!(compacted);
    assert!(result.len() < history.len());
    assert!(small.model_hits().len() >= 1);

    let big = MetaServer::start(200, json!({"data": [{"id": "small", "context_length": 500}]}).to_string(), BASE_REPLY.into());
    let big_cfg = cfg(&big.url, "small", DEFAULT_CONTEXT_CAP, true);
    let (_, _, compacted) = compact_history(&big_cfg, "small", &history, &AtomicBool::new(false), 1.0).unwrap();
    assert!(!compacted);
    assert!(big.model_hits().is_empty());
}

#[test]
fn gui_refresh_context_cap_updates_status_bar_and_model_switch() {
    let sb = sandbox("ctx-gui");
    let server = MetaServer::start(200, json!({"data": [
        {"id": "m", "context_length": 12345},
        {"id": "m-b", "context_length": 77777}
    ]}).to_string(), BASE_REPLY.into());
    let mut c = cfg(&server.url, "m", DEFAULT_CONTEXT_CAP, false);
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].model = Some("m".into());
    let (engine, _rx) = Engine::new(c.clone(), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state.clone(), &sb.state, "m", DEFAULT_CONTEXT_CAP);
    view.refresh_context_cap(&c);
    assert_eq!(view.context_cap, 12_345);
    let bar = status_bar_text(&view);
    assert!(bar.contains("ctx 0/12345"), "{}", bar);

    let id = state.agents[0].id.clone();
    assert_eq!(engine.set_model(&id, Some("m-b")).unwrap(), "m-b");
    c.model = "m-b".into();
    view.refresh_state(engine.rt.state.lock().unwrap().clone());
    view.refresh_context_cap(&c);
    assert_eq!(view.context_cap, 77_777);
    let bar = status_bar_text(&view);
    assert!(bar.contains("m-b") && bar.contains("ctx 0/77777"), "{}", bar);
}

#[test]
fn dynamic_metadata_failure_does_not_leak_secret_in_engine_events() {
    let sb = sandbox("ctx-secret");
    let server = MetaServer::start(500, "server blew up".into(), sse_response(&[text_frame("ok", Some("stop"))]));
    let c = cfg(&server.url, "m", DEFAULT_CONTEXT_CAP, false);
    let (engine, rx) = Engine::new(c, state_with(&sb.root, &sb.state), sb.state.clone());
    let mut sink = VecSink::default();
    let agent = engine.rt.state.lock().unwrap().agents[0].clone();
    let ok = run_agent_turn(&engine.rt, &agent, "hello", &mut sink);
    assert!(ok.is_ok(), "{:?}", ok);
    let events = rx.try_iter().map(|(_, e)| format!("{:?}", e)).collect::<Vec<_>>().join("\n");
    assert!(!events.contains("super-secret-key"), "{}", events);
    assert!(!events.contains("server blew up"), "{}", events);
    assert_eq!(model_context_limit(&engine.rt.config, "m"), DEFAULT_CONTEXT_CAP);
}

#[test]
fn dynamic_fetch_refreshes_credential_on_401_and_retries() {
    let sb = sandbox("ctx-401-refresh");
    let token = json!({"access_token": "st_new", "refresh_token": "r_new", "expires_in": 3600, "token_type": "Bearer"}).to_string();
    let server = MetaServer::start_refresh(json!({"data": [{"id": "m", "context_length": 64_000}]}).to_string(), 200, token);
    let cred = sb.root.join("credential.json");
    fs::write(&cred, json!({"type": "oauth", "server": server.url, "access": "st_old", "refresh": "r_old", "expires": 9_999_999_999_000u64, "orgID": "org-1", "orgName": "Org"}).to_string()).unwrap();
    fs::set_permissions(&cred, fs::Permissions::from_mode(0o600)).unwrap();
    let config_file = sb.root.join("config.json");
    fs::write(&config_file, json!({"base_url": server.url, "model": "m", "credential_file": cred.display().to_string()}).to_string()).unwrap();
    fs::set_permissions(&config_file, fs::Permissions::from_mode(0o600)).unwrap();
    let env = env_map(&[("ORDUST_CONFIG", config_file.display().to_string().as_str()), ("HOME", sb.root.display().to_string().as_str())]);
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(model_context_limit(&resolved.config, "m"), 64_000);
    let hits = server.model_hits();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].headers.get("authorization").map(String::as_str), Some("Bearer st_old"));
    assert_eq!(hits[1].headers.get("authorization").map(String::as_str), Some("Bearer st_new"));
    assert_eq!(server.token_hits().len(), 1);
    assert!(!fs::read_to_string(&cred).unwrap().contains("st_old"));
}

#[test]
fn dynamic_fetch_refresh_failure_falls_back_without_secret_leak() {
    let sb = sandbox("ctx-401-fail");
    let server = MetaServer::start_refresh(json!({"data": [{"id": "m", "context_length": 64_000}]}).to_string(), 400, "{\"error\":\"invalid_grant\"}".into());
    let cred = sb.root.join("credential.json");
    fs::write(&cred, json!({"type": "oauth", "server": server.url, "access": "st_old", "refresh": "r_old", "expires": 9_999_999_999_000u64}).to_string()).unwrap();
    fs::set_permissions(&cred, fs::Permissions::from_mode(0o600)).unwrap();
    let config_file = sb.root.join("config.json");
    fs::write(&config_file, json!({"base_url": server.url, "model": "m", "credential_file": cred.display().to_string()}).to_string()).unwrap();
    fs::set_permissions(&config_file, fs::Permissions::from_mode(0o600)).unwrap();
    let env = env_map(&[("ORDUST_CONFIG", config_file.display().to_string().as_str()), ("HOME", sb.root.display().to_string().as_str())]);
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(model_context_limit(&resolved.config, "m"), DEFAULT_CONTEXT_CAP);
    assert_eq!(server.model_hits().len(), 1);
    assert_eq!(server.token_hits().len(), 1);
    assert!(fs::read_to_string(&cred).unwrap().contains("st_old"));
}

#[test]
fn cancel_skips_models_fetch_and_compaction_summary() {
    let server = MetaServer::start(200, json!({"data": [{"id": "m", "context_length": 100}]}).to_string(), BASE_REPLY.into());
    let c = cfg(&server.url, "m", DEFAULT_CONTEXT_CAP, false);
    let cancel = AtomicBool::new(true);
    assert_eq!(model_context_limit_cancel(&c, "m", &cancel), DEFAULT_CONTEXT_CAP);
    assert!(server.model_hits().is_empty());
    let mut history = vec![msg("system", "sys".into())];
    for i in 0..16 {
        history.push(msg("user", format!("question {} {}", i, "x".repeat(220))));
        history.push(msg("assistant", format!("answer {} {}", i, "y".repeat(220))));
    }
    match compact_history(&c, "m", &history, &cancel, 1.0) {
        Err(err) => assert_eq!(err, CANCELLED),
        Ok(_) => panic!("expected cancelled"),
    }
    assert!(server.hits().is_empty(), "unexpected requests: {:?}", server.hits());
}
