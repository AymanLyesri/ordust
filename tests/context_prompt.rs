use crate::common;
use common::*;
use ordust::gui::model::{
    context_bar, status_bar_text, Action, GuiState, KeyInput, TranscriptKind,
};
use ordust::{calibrate_ratio, compact_history, estimate_tokens, load_session_history, load_state, save_state, Engine, EngineEvent, FunctionCall, State, ToolCall, Workspace};
use std::sync::atomic::AtomicBool;

fn key(c: &str) -> KeyInput {
    KeyInput { key: c.into(), control: false, alt: false, shift: false }
}

fn fixture(root: &std::path::Path, state: &std::path::Path) -> State {
    State {
        ui: Default::default(),
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: root.display().to_string(),
            system_prompt: Some("BASE_WS".into()),
        }],
        agents: vec![agent("a1", "root", root, state)], ..Default::default()
    }
}

#[test]
fn prompt_composition_orders_sections_caps_files_and_skips_missing() {
    let sb = sandbox("prompt-compose");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".config/ordust/agents")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    let base = sb.root.join("base.txt");
    fs::write(&base, "BASE_SYSTEM").unwrap();
    let role = format!("ROLE_HEAD{}ROLE_TAIL", "r".repeat(20_000));
    fs::write(cwd.join(".ordust/agents/angel.md"), &role).unwrap();
    let agents_md = format!("AGENTS_HEAD{}AGENTS_TAIL", "a".repeat(20_000));
    fs::write(cwd.join("AGENTS.md"), &agents_md).unwrap();
    fs::write(sb.state.join("state.json"), serde_json::to_string(&State {
        ui: Default::default(),
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: cwd.display().to_string(),
            system_prompt: Some("WORKSPACE_SYSTEM".into()),
        }],
        agents: vec![], ..Default::default()
    }).unwrap()).unwrap();

    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run")
        .arg("--name")
        .arg("worker-task")
        .arg("--system-prompt-file")
        .arg(&base)
        .current_dir(&cwd)
        .env("HOME", &home)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("OPENAI_BASE_URL", &server.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(status.status.success(), "stderr: {}", String::from_utf8_lossy(&status.stderr));
    let reqs = server.stream_requests();
    let sys = reqs[0]["messages"][0]["content"].as_str().unwrap().to_string();
    let pos = |s: &str| sys.find(s).unwrap_or_else(|| panic!("missing {} in:\n{}", s, &sys[..sys.len().min(400)]));
    assert!(pos("## Environment") < pos("## Tool use policy"));
    assert!(pos("## Tool use policy") < pos("source: assets/SYSTEM.md"));
    assert!(pos("source: assets/SYSTEM.md") < pos("BASE_SYSTEM"));
    assert!(pos("BASE_SYSTEM") < pos("## Orchestration"));
    assert!(pos("## Orchestration") < pos("## Skill: ordust"));
    assert!(pos("## Skill: ordust") < pos("## Role profile: angel"));
    assert!(pos("## Role profile: angel") < pos("## Workspace system prompt"));
    assert!(pos("## Workspace system prompt") < pos("## Project AGENTS.md"));
    assert!(sys.contains("ROLE_HEAD") && !sys.contains("ROLE_TAIL"));
    assert!(sys.contains("AGENTS_HEAD") && !sys.contains("AGENTS_TAIL"));
    let role_section = sys.split("## Role profile: angel").nth(1).unwrap().split("## Workspace system prompt").next().unwrap();
    let agents_section = sys.split("## Project AGENTS.md").nth(1).unwrap();
    assert!(role_section.trim().len() <= 16 * 1024, "role cap exceeded: {}", role_section.len());
    assert!(agents_section.trim().len() <= 16 * 1024, "agents cap exceeded: {}", agents_section.len());

    fs::remove_file(cwd.join(".ordust/agents/angel.md")).unwrap();
    fs::remove_file(cwd.join("AGENTS.md")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/orchestration")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/ordust")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/custom-skill")).unwrap();
    fs::write(home.join(".agents/skills/orchestration/SKILL.md"), "ORCHESTRATION_HOME_SKILL").unwrap();
    fs::write(home.join(".agents/skills/ordust/SKILL.md"), "UNIVERSAL_HOME_SKILL").unwrap();
    fs::write(home.join(".agents/skills/custom-skill/SKILL.md"), "CUSTOM_HOME_SKILL").unwrap();
    fs::write(home.join(".config/ordust/agents/angel.md"), "---\ndescription: Home\nskills: custom-skill\n---\nHOME_ROLE_PROFILE").unwrap();
    let server2 = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let status2 = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run")
        .arg("--name")
        .arg("worker-task")
        .arg("--system-prompt-file")
        .arg(&base)
        .current_dir(&cwd)
        .env("HOME", &home)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("OPENAI_BASE_URL", &server2.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(status2.status.success(), "stderr: {}", String::from_utf8_lossy(&status2.stderr));
    let reqs2 = server2.stream_requests();
    let sys2 = reqs2[0]["messages"][0]["content"].as_str().unwrap();
    assert!(sys2.contains(&format!("## Role profile: angel (source: {})",
        home.join(".config/ordust/agents/angel.md").display())));
    assert!(sys2.contains("HOME_ROLE_PROFILE"));
    assert!(sys2.contains("source: assets/SYSTEM.md"));
    assert!(sys2.contains(&format!("Working directory: {}", cwd.display())));
    assert!(sys2.contains("## Orchestration\nsource: assets/ORCHESTRATION.md"));
    assert!(sys2.contains("## Skill: ordust\nsource: assets/ORDUST.md"));
    assert!(!sys2.contains("ORCHESTRATION_HOME_SKILL") && !sys2.contains("UNIVERSAL_HOME_SKILL"));
    assert!(sys2.contains(&format!("## Skill: custom-skill\nsource: {}\nCUSTOM_HOME_SKILL",
        home.join(".agents/skills/custom-skill/SKILL.md").display())));
    assert!(sys2.contains("WORKSPACE_SYSTEM"));
    assert!(!sys2.contains("## Project AGENTS.md"));
}

#[test]
fn workspace_system_prompt_set_clear_via_model_and_state_roundtrip() {
    let sb = sandbox("gui-ws-prompt");
    let mut view = GuiState::with_model(fixture(&sb.root, &sb.state), &sb.state, "fake-model", 60_000);
    assert_eq!(view.start_workspace_prompt(), Action::Redraw);
    assert_eq!(view.input, "BASE_WS");
    assert!(view.in_input());
    for _ in 0..view.input.chars().count() {
        view.handle_key(key("backspace"));
    }
    for c in "be terse".chars() {
        view.handle_key(key(&c.to_string()));
    }
    assert_eq!(view.handle_key(key("enter")), Action::SetWorkspacePrompt {
        workspace_id: "w1".into(),
        prompt: "be terse".into(),
    });
    view.set_workspace_prompt("w1", "be terse");
    assert_eq!(load_state(&sb.state).unwrap().workspaces[0].system_prompt.as_deref(), Some("be terse"));
    let reloaded = GuiState::with_model(load_state(&sb.state).unwrap(), &sb.state, "fake-model", 60_000);
    assert_eq!(reloaded.state.workspaces[0].system_prompt.as_deref(), Some("be terse"));

    assert_eq!(view.start_workspace_prompt(), Action::Redraw);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert_eq!(load_state(&sb.state).unwrap().workspaces[0].system_prompt.as_deref(), Some("be terse"));

    assert_eq!(view.start_workspace_prompt(), Action::Redraw);
    for _ in 0..view.input.chars().count() {
        view.handle_key(key("backspace"));
    }
    assert_eq!(view.handle_key(key("enter")), Action::SetWorkspacePrompt { workspace_id: "w1".into(), prompt: "".into() });
    view.set_workspace_prompt("w1", "");
    assert_eq!(load_state(&sb.state).unwrap().workspaces[0].system_prompt, None);
}

#[test]
fn compaction_emits_notice_and_persists_summary_in_session() {
    let sb = sandbox("compact-notice");
    let mut replies = Vec::new();
    for i in 0..4 {
        let args = json!({"command": format!("echo MARKER{}_{}", i, "x".repeat(60))}).to_string();
        replies.push(Reply::sse(&[tool_frame(0, Some(&format!("c{}", i)), Some("bash"), Some(&args), Some("tool_calls"))]));
    }
    replies.push(Reply::sse(&[text_frame("done", Some("stop"))]));
    let server = FakeServer::start(replies);
    let (engine, rx) = Engine::new(config(&server.url, 70), fixture(&sb.root, &sb.state), sb.state.clone());
    save_state(&sb.state, &engine.rt.state.lock().unwrap()).unwrap();
    assert!(engine.submit("a1", "go").unwrap());
    let mut notices = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, ev) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if let EngineEvent::Notice(text) = &ev {
            notices.push(text.clone());
        }
        if matches!(ev, EngineEvent::Done(_) | EngineEvent::Error(_)) {
            break;
        }
        assert!(Instant::now() < deadline, "timed out");
    }
    assert!(notices.iter().any(|t| t.starts_with("compacted ") && t.ends_with(" -> summary")), "{:?}", notices);
    let session = load_session_history(&sb.state, "a1");
    assert!(serde_json::to_string(&session).unwrap().contains("SUMMARY_MARKER"));
    let mut view = GuiState::with_model(engine.rt.state.lock().unwrap().clone(), &sb.state, "fake-model", 70);
    view.apply_event("a1", &EngineEvent::Notice(notices[0].clone()));
    assert!(view.transcript_lines().iter().any(|l| l.kind == TranscriptKind::Notice && l.text == notices[0]));
}

#[test]
fn token_ratio_calibrates_clamps_and_applies() {
    assert_eq!(calibrate_ratio(100, 180, 1.0), 1.8);
    assert_eq!(calibrate_ratio(100, 400, 1.0), 2.0);
    assert_eq!(calibrate_ratio(100, 20, 1.0), 0.5);
    assert_eq!(calibrate_ratio(0, 400, 1.25), 1.25);
    let msgs = vec![msg("user", Some("some prompt text"))];
    assert!(estimate_tokens(&msgs, 2.0) > estimate_tokens(&msgs, 1.0));

    let sb = sandbox("ratio-calibration");
    let server = FakeServer::start(vec![Reply::sse(&[
        usage_frame(40_000, 5),
        text_frame("ok", Some("stop")),
    ])]);
    let rt = runtime(&server.url, fixture(&sb.root, &sb.state), &sb.state, 60_000);
    let a = rt.state.lock().unwrap().agents[0].clone();
    let mut sink = VecSink::default();
    run_agent_turn(&rt, &a, "hi", &mut sink).unwrap();
    assert_eq!(rt.state.lock().unwrap().agents[0].token_ratio, 2.0);

    let mut history = Vec::new();
    for i in 0..6 {
        history.push(msg("user", Some(&format!("MARKER{}_{}", i, "x".repeat(40)))));
        history.push(msg("assistant", Some("reply")));
    }
    let small = config(&server.url, 100);
    let (_, _, compacted_low) = compact_history(&small, &small.model, &history, &AtomicBool::new(false), 1.0).unwrap();
    let summary_server = FakeServer::start(vec![Reply::json(
        "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"SUMMARY_MARKER\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5}}"
    )]);
    let small2 = config(&summary_server.url, 100);
    let (_, _, compacted_high) = compact_history(&small2, &small2.model, &history, &AtomicBool::new(false), 2.0).unwrap();
    assert!(!compacted_low);
    assert!(compacted_high);
}

#[test]
fn manual_compact_on_idle_agent_updates_session_notice_and_gui_key() {
    let sb = sandbox("manual-compact");
    let mut history = Vec::new();
    for i in 0..8 {
        history.push(msg("user", Some(&format!("MARKER{}_{}", i, "y".repeat(40)))));
        history.push(msg("assistant", Some("answer")));
    }
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&history).unwrap() + "\n").unwrap();
    let server = FakeServer::start(vec![Reply::json(
        "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"SUMMARY_MARKER\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5}}"
    )]);
    let (engine, rx) = Engine::new(config(&server.url, 80), fixture(&sb.root, &sb.state), sb.state.clone());
    save_state(&sb.state, &engine.rt.state.lock().unwrap()).unwrap();
    assert!(engine.compact("a1").unwrap());
    let (_, ev) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(&ev, EngineEvent::Notice(t) if t.starts_with("compacted ") && t.ends_with(" -> summary")), "{:?}", ev);
    let session = load_session_history(&sb.state, "a1");
    assert!(serde_json::to_string(&session).unwrap().contains("SUMMARY_MARKER"));
    assert!(!serde_json::to_string(&session).unwrap().contains("MARKER0"));

    let mut view = GuiState::with_model(engine.rt.state.lock().unwrap().clone(), &sb.state, "fake-model", 80);
    assert_eq!(view.handle_key(key("c")), Action::Compact { agent_id: "a1".into() });
    let mut working = view.state.clone();
    working.agents[0].status = "working".into();
    view.refresh_state(working);
    assert_eq!(view.handle_key(key("c")), Action::None);
}

#[test]
fn manual_compact_works_below_cap_with_pi_structured_summary_and_update() {
    let sb = sandbox("manual-compact-pi");
    let mut history = Vec::new();
    for i in 0..6 {
        history.push(msg("user", Some(&format!("MARKER{}_{}", i, "y".repeat(40)))));
        history.push(msg("assistant", Some(&format!("answer {}", i))));
    }
    history[1].tool_calls = Some(vec![ToolCall {
        id: "c0".into(),
        kind: "function".into(),
        function: FunctionCall { name: "bash".into(), arguments: json!({"command": "echo TOOL_MARKER"}).to_string() },
    }]);
    history.insert(2, msg("tool", Some(&format!("TOOL_RESULT_MARKER{}", "z".repeat(2500)))));
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&history).unwrap() + "\n").unwrap();
    let server = FakeServer::start(vec![]);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), fixture(&sb.root, &sb.state), sb.state.clone());
    save_state(&sb.state, &engine.rt.state.lock().unwrap()).unwrap();
    assert!(engine.compact("a1").unwrap());
    let (_, ev) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(&ev, EngineEvent::Notice(t) if t.starts_with("compacted ") && t.ends_with(" -> summary")), "{:?}", ev);
    let session = load_session_history(&sb.state, "a1");
    let saved = serde_json::to_string(&session).unwrap();
    assert!(saved.contains("SUMMARY_MARKER"));
    assert!(!saved.contains("MARKER0"));
    assert!(saved.contains("MARKER5"));
    let summaries = server.summary_requests();
    assert_eq!(summaries.len(), 1);
    let msgs = summaries[0]["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["role"], "system");
    let sys = msgs[0]["content"].as_str().unwrap();
    assert!(sys.contains("summarization assistant") && sys.contains("Do NOT continue the conversation"));
    assert_eq!(msgs[1]["role"], "user");
    let body = msgs[1]["content"].as_str().unwrap();
    assert!(body.contains("<conversation>") && body.contains("[User]:") && body.contains("[Assistant]:"));
    assert!(body.contains("[Assistant tool calls]: bash(command=\"echo TOOL_MARKER\")"));
    assert!(body.contains("[Tool result]: TOOL_RESULT_MARKER") && body.contains("... [truncated]"));
    assert!(!body.contains(&"z".repeat(2500)));
    assert!(body.contains("## Goal") && body.contains("## Critical Context"));
    assert!(!body.contains("<previous-summary>"));
    assert!(!body.contains("MARKER5"), "recent tail should not be in summarization request");

    assert!(engine.compact("a1").unwrap());
    let summaries2 = server.summary_requests();
    assert_eq!(summaries2.len(), 2);
    let body2 = summaries2[1]["messages"][1]["content"].as_str().unwrap();
    assert!(body2.contains("<previous-summary>") && body2.contains("SUMMARY_MARKER"));
    assert!(body2.contains("PRESERVE all existing information"));
}

#[test]
fn context_bar_renders_cells_and_thresholds() {
    assert_eq!(context_bar(0, 1000), ("[░░░░░░░░░░]".to_string(), 0));
    assert_eq!(context_bar(750, 1000), ("[███████░░░]".to_string(), 1));
    assert_eq!(context_bar(900, 1000), ("[█████████░]".to_string(), 2));
    assert_eq!(context_bar(1000, 1000), ("[██████████]".to_string(), 2));

    let sb = sandbox("context-bar");
    let mut view = GuiState::with_model(fixture(&sb.root, &sb.state), &sb.state, "fake-model", 1000);
    view.history_tokens.insert("a1".into(), 800);
    let text = status_bar_text(&view);
    assert!(text.contains("ctx 800/1000 (80.0%)"), "{}", text);
    assert!(!text.contains("[████████░░]"), "{}", text);
}
