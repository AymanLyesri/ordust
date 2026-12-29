use crate::common;
use common::*;
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::gui::model::{
    status_bar_parts, status_bar_text, Action, Focus, GuiState, InputAction, KeyInput, ModelChoice,
};
use ordust::{FallbackModel, Pricing};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn wait_until<F: FnMut() -> bool>(mut cond: F, timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cond(), "condition not reached in {:?}", timeout);
}

fn has_event(events: &[(String, EngineEvent)], pred: impl Fn(&EngineEvent) -> bool) -> bool {
    events.iter().any(|(_, e)| pred(e))
}

fn key(name: &str) -> KeyInput {
    KeyInput { key: name.into(), control: false, alt: false, shift: false }
}

fn fallback(url: &str, provider: &str, model: &str) -> FallbackModel {
    FallbackModel {
        provider: Some(provider.into()),
        base_url: url.into(),
        model: model.into(),
        api_key: Some("fallback-secret-key".into()),
        headers: HashMap::new(),
        credential: Arc::new(Mutex::new(None)),
    }
}

fn env_config(name: &str, body: &str) -> (HashMap<String, String>, String, std::path::PathBuf) {
    let sb = sandbox(name);
    let cfg = sb.root.join("config.json");
    fs::write(&cfg, body).unwrap();
    let mut env = HashMap::new();
    env.insert("HOME".into(), sb.root.display().to_string());
    env.insert("ORDUST_CONFIG".into(), cfg.display().to_string());
    env.insert("ORDUST_STATE_DIR".into(), sb.state.display().to_string());
    (env, cfg.display().to_string(), sb.root.clone())
}

#[test]
fn config_parses_fallback_models_and_max_cost_precedence() {
    let sb = sandbox("pc-config");
    let cfg = sb.root.join("config.json");
    let cred = sb.root.join("cred.json");
    fs::write(&cred, serde_json::json!({
        "type": "oauth", "server": "https://auth.example.test",
        "access": "acc", "refresh": "ref", "expires": 9999999999999u64
    }).to_string()).unwrap();
    let body = serde_json::json!({
        "base_url": "https://api.primary.test/v1",
        "api_key": "pk",
        "model": "pm",
        "max_cost_usd": 1.5,
        "fallback_models": [
            {"provider": "backup", "base_url": "https://api.backup.test/v1", "model": "bm", "api_key": "bk",
             "headers": {"X-Test": "1"}},
            {"base_url": "https://api.third.test/v1", "model": "tm", "credential_file": cred.display().to_string()}
        ]
    });
    fs::write(&cfg, body.to_string()).unwrap();
    let mut env = HashMap::new();
    env.insert("HOME".to_string(), sb.root.display().to_string());
    env.insert("ORDUST_CONFIG".to_string(), cfg.display().to_string());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.max_cost_usd, Some(1.5));
    assert_eq!(resolved.config.fallback_models.len(), 2);
    let first = &resolved.config.fallback_models[0];
    assert_eq!(first.provider.as_deref(), Some("backup"));
    assert_eq!(first.model, "bm");
    assert_eq!(first.headers.get("X-Test").map(String::as_str), Some("1"));
    assert_eq!(first.api_key.as_deref(), Some("bk"));
    let second = &resolved.config.fallback_models[1];
    assert_eq!(second.model, "tm");
    assert!(second.credential.lock().unwrap().is_some());
    env.insert("ORDUST_MAX_COST_USD".into(), "2.5".into());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.max_cost_usd, Some(2.5));
    let (overrides, _) = parse_args(["--max-cost-usd".to_string(), "3".to_string()], false).unwrap();
    let resolved = resolve(overrides, &env).unwrap();
    assert_eq!(resolved.config.max_cost_usd, Some(3.0));
    assert!(parse_args(["--max-cost-usd".to_string(), "-1".to_string()], false).is_err());
    assert!(parse_args(["--max-cost-usd".to_string(), "abc".to_string()], false).is_err());
    env.insert("ORDUST_MAX_COST_USD".into(), "nope".into());
    assert!(resolve(CliOverrides::default(), &env).err().unwrap().contains("ORDUST_MAX_COST_USD"));
    env.remove("ORDUST_MAX_COST_USD");
    for (bad_body, needle) in [
        (serde_json::json!({"model": "m", "api_key": "k", "fallback_models": {}}), "expected an array"),
        (serde_json::json!({"model": "m", "api_key": "k", "fallback_models": [{"base_url": "https://x.test", "api_key": "k"}]}), "missing non-empty \"model\""),
        (serde_json::json!({"model": "m", "api_key": "k", "fallback_models": [{"base_url": "ftp://x", "model": "bm", "api_key": "k"}]}), "base_url"),
        (serde_json::json!({"model": "m", "api_key": "k", "fallback_models": [{"base_url": "https://x.test", "model": "bm"}]}), "missing \"api_key\" or \"credential_file\""),
        (serde_json::json!({"model": "m", "api_key": "k", "max_cost_usd": -0.5}), "max_cost_usd"),
    ] {
        fs::write(&cfg, bad_body.to_string()).unwrap();
        let err = resolve(CliOverrides::default(), &env).err().expect("expected error");
        assert!(err.contains(needle), "needle={} err={}", needle, err);
    }
}

#[test]
fn fallback_chain_runs_next_provider_and_emits_notice() {
    let sb = sandbox("pc-fallback");
    let primary = FakeServer::start(vec![
        Reply::status("500 Internal Server Error", "primary down"),
        Reply::status("500 Internal Server Error", "primary down"),
    ]);
    let backup = FakeServer::start(vec![Reply::sse(&[text_frame("FROM FALLBACK", Some("stop"))])]);
    let mut cfg = config(&primary.url, 60_000);
    cfg.max_retries = 0;
    cfg.fallback_models = vec![fallback(&backup.url, "backup", "backup-model")];
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx.try_iter().collect();
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "FROM FALLBACK")), "{:?}", events);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Notice(n) if n.contains("falling back to backup/backup-model"))), "{:?}", events);
    assert_eq!(primary.requests().len(), 1);
    assert_eq!(backup.requests().len(), 1);
    assert_eq!(backup.requests()[0]["model"], "backup-model");
    assert!(!format!("{:?}", events).contains("fallback-secret-key"));
}

#[test]
fn explicit_fallback_model_selection_skips_primary() {
    let sb = sandbox("pc-select-fallback");
    let primary = FakeServer::start(vec![Reply::sse(&[text_frame("PRIMARY", Some("stop"))])]);
    let backup = FakeServer::start(vec![Reply::sse(&[text_frame("SELECTED FALLBACK", Some("stop"))])]);
    let mut cfg = config(&primary.url, 60_000);
    cfg.fallback_models = vec![fallback(&backup.url, "backup", "backup-model")];
    let mut st = state_with(&sb.root, &sb.state);
    st.agents[0].model = Some("backup-model".into());
    let (engine, rx) = Engine::new(cfg, st, sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx.try_iter().collect();
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Done(t) if t == "SELECTED FALLBACK")), "{:?}", events);
    assert_eq!(primary.requests().len(), 0);
    assert_eq!(backup.requests().len(), 1);
    assert_eq!(backup.requests()[0]["model"], "backup-model");
}

#[test]
fn fallback_on_retry_after_and_all_providers_failed() {
    let sb = sandbox("pc-all-fail");
    let primary = FakeServer::start(vec![
        Reply::Raw("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy".into()),
    ]);
    let backup = FakeServer::start(vec![Reply::status("503 Service Unavailable", "down")]);
    let mut cfg = config(&primary.url, 60_000);
    cfg.max_retries = 0;
    cfg.fallback_models = vec![fallback(&backup.url, "backup", "backup-model")];
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx.try_iter().collect();
    let err = events.iter().find_map(|(_, e)| match e {
        EngineEvent::Error(err) => Some(err.clone()),
        _ => None,
    }).expect("expected error");
    assert!(err.contains("all 2 providers failed"), "{}", err);
    assert!(err.contains("deepseek-v4.1-flash"), "{}", err);
    assert!(err.contains("backup/backup-model"), "{}", err);
    assert!(!err.contains("fallback-secret-key"));
}

#[test]
fn cost_guard_warns_then_stops_before_next_request() {
    let sb = sandbox("pc-cost");
    let frames = vec![
        usage_frame(1000, 0),
        tool_frame(0, Some("c1"), Some("read"), Some("{\"path\":\"/nonexistent-cost-guard\"}"), Some("tool_calls")),
    ];
    let server = FakeServer::start(vec![Reply::sse(&frames)]);
    let mut cfg = config(&server.url, 60_000);
    cfg.max_cost_usd = Some(0.001);
    cfg.pricing.insert("deepseek-v4.1-flash".into(), Pricing { input_per_mtok: 1.0, output_per_mtok: 0.0, cache_read_per_mtok: None });
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx.try_iter().collect();
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Notice(n) if n.contains("cost warning: 90% of max_cost_usd used"))), "{:?}", events);
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Error(err) if err.contains("cost budget exceeded"))), "{:?}", events);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "error");
}

#[test]
fn cost_guard_uses_fetched_pricing_unless_config_prices_model() {
    let sb = sandbox("pc-cost-fetched");
    let frames = vec![usage_frame(1_000_000, 0), text_frame("ok", Some("stop"))];
    let server = FakeServer::start(vec![Reply::sse(&frames)]);
    let mut cfg = config(&server.url, 60_000);
    cfg.model = "deepseek-v4.1-flash".into();
    cfg.max_cost_usd = Some(0.01);
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    assert_eq!(server.requests().len(), 1);
    let events: Vec<_> = rx.try_iter().collect();
    assert!(!has_event(&events, |e| matches!(e, EngineEvent::Error(_))), "{:?}", events);

    let sb2 = sandbox("pc-cost-fetched-override");
    let frames2 = vec![
        usage_frame(1_000_000, 0),
        tool_frame(0, Some("c1"), Some("read"), Some("{\"path\":\"/nonexistent-cost-guard\"}"), Some("tool_calls")),
    ];
    let server2 = FakeServer::start(vec![Reply::sse(&frames2)]);
    let mut cfg2 = config(&server2.url, 60_000);
    cfg2.model = "deepseek-v4.1-flash".into();
    cfg2.max_cost_usd = Some(0.01);
    let _ = ordust::model_pricing(&cfg2, "deepseek-v4.1-flash");
    cfg2.pricing.insert("deepseek-v4.1-flash".into(), Pricing {
        input_per_mtok: 10.0, output_per_mtok: 10.0, cache_read_per_mtok: None,
    });
    let (engine2, rx2) = Engine::new(cfg2, state_with(&sb2.root, &sb2.state), sb2.state.clone());
    assert!(engine2.submit("a1", "go").unwrap());
    wait_until(|| !engine2.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx2.try_iter().collect();
    assert!(has_event(&events, |e| matches!(e, EngineEvent::Notice(n) if n.contains("cost warning: 90% of max_cost_usd used ($10.0000/$0.0100)"))), "{:?}", events);
    assert!(server2.requests().len() >= 1);
}

#[test]
fn reported_cost_takes_precedence_over_pricing_guard() {
    let sb = sandbox("pc-cost-reported");
    let cost_frame = sse_frame(json!({"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "cost": 0.5}}));
    let frames = vec![
        cost_frame,
        tool_frame(0, Some("c1"), Some("read"), Some("{\"path\":\"/nonexistent-cost-guard\"}"), Some("tool_calls")),
    ];
    let server = FakeServer::start(vec![Reply::sse(&frames)]);
    let mut cfg = config(&server.url, 60_000);
    cfg.max_cost_usd = Some(0.4);
    let (engine, rx) = Engine::new(cfg, state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "go").unwrap());
    wait_until(|| !engine.is_active("a1"), Duration::from_secs(5));
    let events: Vec<_> = rx.try_iter().collect();
    let err = events.iter().find_map(|(_, e)| match e {
        EngineEvent::Error(err) => Some(err.clone()),
        _ => None,
    }).expect("expected error");
    assert!(err.contains("cost budget exceeded"), "{}", err);
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn model_picker_filters_keys_and_builds_actions() {
    let sb = sandbox("pc-picker");
    let mut view = GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000);
    assert!(!view.open_model_picker());
    view.set_model_choices(vec![
        ModelChoice { provider: "openai".into(), model: "fake-model".into(), primary: true },
        ModelChoice { provider: "backup".into(), model: "backup-model".into(), primary: false },
        ModelChoice { provider: "third".into(), model: "third-model".into(), primary: false },
    ]);
    view.focus = Focus::Input;
    view.set_input("/model".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::Redraw)));
    assert!(view.model_picker_visible());
    assert_eq!(view.model_picker_items().len(), 3);
    assert!(view.input.is_empty());
    view.model_picker_push("backup");
    assert_eq!(view.model_picker_items().len(), 1);
    assert_eq!(view.model_picker_items()[0].label(), "backup/backup-model");
    view.model_picker_backspace();
    view.model_picker_backspace();
    view.model_picker_backspace();
    view.model_picker_backspace();
    view.model_picker_backspace();
    view.model_picker_backspace();
    assert_eq!(view.model_picker_items().len(), 3);
    view.move_model_picker(-1);
    assert_eq!(view.model_picker_selected, 2);
    view.move_model_picker(1);
    assert_eq!(view.model_picker_selected, 0);
    assert_eq!(view.handle_key(key("down")), Action::Redraw);
    assert_eq!(view.model_picker_selected, 1);
    assert_eq!(view.handle_key(key("enter")), Action::SetModel { agent_id: "a1".into(), model: Some("backup-model".into()) });
    assert!(!view.model_picker_visible());
    assert!(view.open_model_picker());
    assert_eq!(view.model_picker_choose(0), Action::SetModel { agent_id: "a1".into(), model: None });
    assert!(view.open_model_picker());
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.model_picker_visible());
    view.set_input("/model typed-model".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::SetModel { agent_id: "a1".into(), model: Some("typed-model".into()) })));
}

#[test]
fn model_picker_shows_provider_before_model_and_cost_level() {
    let sb = sandbox("pc-provider");
    let mut view = GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000);
    view.provider = "openai".into();
    view.set_model_choices(vec![
        ModelChoice { provider: "openai".into(), model: "fake-model".into(), primary: true },
        ModelChoice { provider: "backup".into(), model: "backup-model".into(), primary: false },
    ]);
    view.state.agents[0].model = Some("backup-model".into());
    view.refresh_state(view.state.clone());
    assert_eq!(view.effective_provider(), "backup");
    assert!(status_bar_text(&view).contains("backup/backup-model"), "{}", status_bar_text(&view));
    view.set_model_choices(vec![ModelChoice { provider: "openai".into(), model: "fake-model".into(), primary: true }]);
    view.state.agents[0].model = None;
    view.max_cost_usd = Some(1.0);
    view.state.agents[0].reported_cost = 0.5;
    view.refresh_state(view.state.clone());
    let (_, _, _, level) = status_bar_parts(&view);
    assert_eq!(level, 0);
    view.state.agents[0].reported_cost = 0.8;
    view.refresh_state(view.state.clone());
    assert_eq!(status_bar_parts(&view).3, 1);
    view.state.agents[0].reported_cost = 0.95;
    view.refresh_state(view.state.clone());
    assert_eq!(status_bar_parts(&view).3, 2);
}
