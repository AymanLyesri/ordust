use crate::common;

use common::{sandbox, sse_frame, text_frame, FakeServer, Reply};
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::gui::model::{format_cache_hit, format_cost, status_bar_parts, status_bar_text, status_glyph, status_glyph_at, GuiState, Phase};
use ordust::{derive_provider, load_state, parse_usage, tok_per_s, Agent, Engine, EngineEvent, State, Workspace};
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn agent(status: &str) -> Agent {
    Agent {
        id: "a1".into(),
        name: "root".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/work/proj".into(),
        status: status.into(),
        session_file: String::new(),
        created: 1,
        prompt_tokens: 200,
        completion_tokens: 50,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    }
}

fn view(a: Agent, model: &str) -> GuiState {
    let dir = std::path::PathBuf::from("/tmp/ordust-scratch");
    let _ = std::fs::create_dir_all(&dir);
    let state = State {
        ui: Default::default(),
        agents: vec![a],
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: "/work/proj".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
    };
    GuiState::with_model(state, &dir, model, 1000)
}

#[test]
fn provider_derives_from_host_and_honors_override() {
    assert_eq!(derive_provider("https://opencode.ai/inference/go/openai/v1", None), "opencode");
    assert_eq!(derive_provider("https://api.openai.com/v1", None), "openai");
    assert_eq!(derive_provider("http://localhost:11434/v1", None), "localhost");
    assert_eq!(derive_provider("https://inference.example.com:8443/api", None), "example");
    assert_eq!(derive_provider("https://www.anthropic.com/v1", None), "anthropic");
    assert_eq!(derive_provider("not a url", None), "openai");
    assert_eq!(derive_provider("https://api.openai.com/v1", Some("  my-provider ")), "my-provider");
    assert_eq!(derive_provider("https://api.openai.com/v1", Some("   ")), "openai");
}

#[test]
fn provider_config_precedence_cli_env_file_default() {
    let sb = sandbox("provider-config");
    let path = sb.state.join("config.json");
    std::fs::write(&path, r#"{"api_key":"k","model":"m","provider":"file-provider"}"#).unwrap();
    let mut env = HashMap::new();
    env.insert("ORDUST_CONFIG".into(), path.display().to_string());
    env.insert("HOME".into(), sb.root.display().to_string());
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.provider.as_deref(), Some("file-provider"));
    env.insert("ORDUST_PROVIDER".into(), "env-provider".into());
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.provider.as_deref(), Some("env-provider"));
    let mut overrides = CliOverrides::default();
    overrides.provider = Some("cli-provider".into());
    assert_eq!(resolve(overrides, &env).unwrap().config.provider.as_deref(), Some("cli-provider"));
    let (parsed, _) = parse_args(["--provider", "cli-provider"].into_iter().map(str::to_string), false).unwrap();
    assert_eq!(parsed.provider.as_deref(), Some("cli-provider"));
    env.remove("ORDUST_CONFIG");
    env.remove("ORDUST_PROVIDER");
    env.insert("OPENAI_API_KEY".into(), "k".into());
    env.insert("ORDUST_MODEL".into(), "m".into());
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.provider, None);
}

#[test]
fn tok_per_s_clamps_and_handles_zero_duration() {
    assert_eq!(tok_per_s(50, 1000), 50.0);
    assert_eq!(tok_per_s(100, 500), 200.0);
    assert_eq!(tok_per_s(0, 100), 0.0);
    assert_eq!(tok_per_s(50, 0), 0.0);
    assert_eq!(tok_per_s(u64::MAX, 1), 9999.0);
}

#[test]
fn parse_usage_reads_cache_shapes_and_cost() {
    let cases = [
        json!({"usage": {"prompt_tokens": 100, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 40}}}),
        json!({"usage": {"prompt_tokens": 100, "completion_tokens": 20, "cached_tokens": 40}}),
        json!({"usage": {"prompt_tokens": 100, "completion_tokens": 20, "prompt_cache_hit_tokens": 40}}),
        json!({"usage": {"prompt_tokens": 100, "completion_tokens": 20, "cache_read_input_tokens": 40}}),
    ];
    for value in cases {
        let u = parse_usage(&value).unwrap();
        assert_eq!(u.cached_tokens, Some(40), "{}", value);
    }
    let with_cost = parse_usage(&json!({"usage": {"prompt_tokens": 10, "completion_tokens": 5, "cost": 0.0125}})).unwrap();
    assert_eq!(with_cost.reported_cost, Some(0.0125));
    assert_eq!(parse_usage(&json!({"usage": {}})).unwrap().cached_tokens, None);
    assert!(parse_usage(&json!({})).is_none());
}

#[test]
fn cache_hit_percent_and_format() {
    assert_eq!(format_cache_hit(42, 100), "cache 42%");
    assert_eq!(format_cache_hit(0, 100), "cache 0%");
    assert_eq!(format_cache_hit(50, 0), "cache —");
    assert_eq!(format_cache_hit(200, 100), "cache 100%");
}

#[test]
fn cost_source_precedence_reported_pricing_unknown() {
    let mut a = agent("idle");
    let mut pricing: HashMap<String, ordust::Pricing> = HashMap::new();
    assert_eq!(format_cost(0.0, pricing.get("fake-model"), a.prompt_tokens, a.completion_tokens, a.cached_tokens), "$—");
    pricing.insert("fake-model".into(), ordust::Pricing { input_per_mtok: 5.0, output_per_mtok: 10.0, cache_read_per_mtok: None });
    assert_eq!(format_cost(0.0, pricing.get("fake-model"), a.prompt_tokens, a.completion_tokens, a.cached_tokens), "$0.0015");
    assert_eq!(format_cost(0.0, pricing.get("other-model"), a.prompt_tokens, a.completion_tokens, a.cached_tokens), "$—");
    a.reported_cost = 0.25;
    assert_eq!(format_cost(a.reported_cost, pricing.get("fake-model"), a.prompt_tokens, a.completion_tokens, a.cached_tokens), "$0.2500");
}

#[test]
fn status_bar_shows_provider_model_rate_cache_and_cost() {
    let mut a = agent("idle");
    a.last_tok_s = 12.34;
    a.cached_tokens = 84;
    let mut v = view(a, "gpt-4o-mini");
    v.history_tokens.insert("a1".into(), 250);
    v.provider = "opencode".into();
    v.pricing.insert("deepseek-v4.1-flash".into(), ordust::Pricing { input_per_mtok: 1.0, output_per_mtok: 2.0, cache_read_per_mtok: None });
    let text = status_bar_text(&v);
    assert!(text.contains("opencode/deepseek-v4.1-flash"), "{}", text);
    assert!(text.contains("12.3 tok/s"), "{}", text);
    assert!(text.contains("cache 42%"), "{}", text);
    assert!(text.contains("$0.0003"), "{}", text);
    assert!(!text.contains('\n'));

    let (left, _, right, _) = status_bar_parts(&v);
    assert!(left.starts_with("opencode/deepseek-v4.1-flash"));
    assert!(left.contains("ctx 250/1000 (25.0%) "), "{}", left);
    assert!(right.contains("12.3 tok/s") && right.contains("cache 42%"));
    let cells: Vec<&str> = right.split(" | ").map(str::trim).collect();
    assert_eq!(cells.len(), 6, "{}", right);
    assert_eq!(cells[0], "12.3 tok/s");
    assert_eq!(cells[1], "cache 42%");
    assert_eq!(cells[3], "$0.0003");
    assert_eq!(cells[4], "0 queued");
    assert!(!right.contains(','), "right cells must use | separators: {}", right);
}

#[test]
fn status_bar_stays_contained_with_long_fields() {
    let mut a = agent("blocked");
    a.prompt_tokens = 0;
    a.cwd = format!("/work/{}/deep/path", "x".repeat(200));
    a.pending_question = Some("q".repeat(300));
    a.pending_approval = Some(ordust::PendingApproval { tool: "bash".into(), summary: "rm -rf /tmp/x".into() });
    let mut v = view(a, &"m".repeat(120));
    v.provider = "long-provider-name-that-should-be-truncated".into();
    let bar = status_bar_text(&v);
    assert!(bar.len() <= 340, "status bar too long: {}", bar.len());
    assert!(bar.contains(" | needs you: "));
    assert!(bar.contains(" | approval pending: "));
    assert!(bar.contains("$—"));
    assert!(bar.contains("0.0 tok/s"));
    assert!(bar.contains("cache —"));
}

#[test]
fn status_bar_shows_working_phases_and_no_context_bar() {
    let mut v = view(agent("working"), "fake-model");
    v.history_tokens.insert("a1".into(), 250);
    v.provider = "opencode".into();
    let (left, bar, right, _) = status_bar_parts(&v);
    assert!(bar.is_empty(), "ctx bar must be removed: {}", bar);
    assert!(left.contains("ctx 250/1000 (25.0%) "), "{}", left);
    assert!(left.contains("opencode/deepseek-v4.1-flash | yolo |") && left.contains("| angel |"), "{}", left);
    assert!(right.contains("0.0 tok/s") && right.contains("↑200 ↓50") && right.contains("0 queued") && right.contains("/work/proj"), "{}", right);
    assert!(!status_bar_text(&v).contains('█') && !status_bar_text(&v).contains('░'));

    for (phase, label) in [
        (Phase::Sending, "sending"),
        (Phase::Sent, "sent"),
        (Phase::Thinking, "thinking"),
        (Phase::Replying, "replying"),
        (Phase::Executing, "executing"),
        (Phase::Done, "done"),
    ] {
        v.apply_event("a1", &EngineEvent::Phase(phase));
        let (left, bar, _, _) = status_bar_parts(&v);
        let glyph = if phase == Phase::Done { status_glyph("done") } else { status_glyph_at("working", v.spinner_tick) };
        assert!(bar.is_empty());
        assert!(left.contains(&format!("{} {}", glyph, label)), "{}", left);
        assert!(left.contains("ctx 250/1000 (25.0%) "), "{}", left);
    }

    v.state.agents[0].status = "blocked".into();
    v.refresh_state(v.state.clone());
    let text = status_bar_text(&v);
    assert!(text.contains("| blocked | "), "{}", text);
    assert!(!text.contains("sending") && !text.contains("done "), "{}", text);
}

#[test]
fn fake_server_turn_records_rate_cache_and_reported_cost() {
    let frames = vec![
        text_frame("hello", Some("stop")),
        sse_frame(json!({"choices": [], "usage": {
            "prompt_tokens": 100,
            "completion_tokens": 50,
            "prompt_tokens_details": {"cached_tokens": 25},
            "cost": 0.004
        }})),
    ];
    let server = FakeServer::start(vec![Reply::sse(&frames)]);
    let sb = sandbox("status-engine");
    let mut cfg = common::config(&server.url, 60_000);
    cfg.provider = Some("my-provider".into());
    let mut root = agent("idle");
    root.prompt_tokens = 0;
    root.completion_tokens = 0;
    let state = State {
        ui: Default::default(),
        agents: vec![root],
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: sb.root.display().to_string(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
    };
    let (engine, rx) = Engine::new(cfg, state, sb.state.clone());
    assert!(engine.submit("a1", "hi").unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let saved = loop {
        let s = load_state(&sb.state).unwrap();
        if s.agents.iter().any(|a| a.id == "a1" && (a.status == "done" || a.status == "error")) || Instant::now() > deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let events: Vec<_> = rx.try_iter().collect();
    assert!(!events.iter().any(|(_, e)| matches!(e, EngineEvent::Error(_))), "events: {:?}", events);
    let a = saved.agents.iter().find(|a| a.id == "a1").unwrap();
    assert!(a.last_tok_s > 0.0, "rate not recorded: {}", a.last_tok_s);
    assert_eq!(a.cached_tokens, 25);
    assert_eq!(a.prompt_tokens, 100);
    assert_eq!(a.completion_tokens, 50);
    assert!((a.reported_cost - 0.004).abs() < 1e-9);
    let mut v = GuiState::with_model(saved.clone(), &sb.state, "fake-model", 60_000);
    v.provider = "my-provider".into();
    let text = status_bar_text(&v);
    assert!(text.contains("my-provider/deepseek-v4.1-flash"), "{}", text);
    assert!(text.contains("$0.0040"), "{}", text);
    assert!(text.contains("cache 25%"), "{}", text);
    assert!(text.contains("tok/s"), "{}", text);
    assert_eq!(saved.agents[0].status, "done");
    drop(server);
}
