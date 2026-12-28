use crate::common;
use common::*;
use ordust::gui::model::{
    format_tree_row, inspect_at, Action, EngineEvent, Focus, GuiState, InspectRequest, KeyInput,
    LayoutGeometry, TranscriptKind, ARROW_WIDTH, CARD_MARGIN, HEADER_HEIGHT, ROW_HEIGHT, STATUS_HEIGHT,
};
use ordust::{load_session_history, load_state, save_state, SessionInfo, State, DEFAULT_CONTEXT_CAP};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

const CAP: usize = 60_000;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn ctrl(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: true, alt: false, shift: false }
}

fn fixture_state(sb: &Sandbox) -> State {
    state_with(&sb.root, &sb.state)
}

fn drain(rx: &Receiver<(String, EngineEvent)>) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Ok((_, ev)) = rx.try_recv() {
        events.push(ev);
    }
    events
}

fn wait_events(rx: &Receiver<(String, EngineEvent)>) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok((_, ev)) = rx.recv_timeout(Duration::from_millis(100)) {
            let done = matches!(ev, EngineEvent::Done(_) | EngineEvent::Error(_));
            events.push(ev);
            if done {
                return events;
            }
        }
    }
    panic!("turn did not finish");
}

fn wait_done(rx: &Receiver<(String, EngineEvent)>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok((_, ev)) = rx.recv_timeout(Duration::from_millis(100)) {
            if matches!(ev, EngineEvent::Done(_) | EngineEvent::Error(_)) {
                return;
            }
        }
    }
    panic!("turn did not finish");
}

#[test]
fn selection_and_copy_text_with_reverse_drag_and_last_assistant_fallback() {
    let sb = sandbox("sel");
    let mut view = GuiState::with_model(fixture_state(&sb), &sb.state, "fake-model", CAP);
    view.apply_event("a1", &EngineEvent::TextDelta("first line".into()));
    view.apply_event("a1", &EngineEvent::ToolCall { name: "bash".into(), arguments: "{}".into() });
    view.apply_event("a1", &EngineEvent::ToolResult { name: "bash".into(), result: "ok".into() });
    view.apply_event("a1", &EngineEvent::TextDelta("last assistant".into()));
    let lines = view.transcript_lines();
    assert_eq!(lines.len(), 4);

    view.start_selection(0);
    view.extend_selection(2);
    assert_eq!(view.selection_range(), Some((0, 2)));
    assert_eq!(view.copied_text(), "first line\nbash {}\nbash ok");

    view.start_selection(2);
    view.extend_selection(0);
    assert_eq!(view.selection_range(), Some((0, 2)));

    view.clear_selection();
    assert_eq!(view.selection_range(), None);
    assert_eq!(view.copied_text(), "last assistant");
    assert_eq!(lines[3].kind, TranscriptKind::Assistant);
    assert_eq!(view.line_at_y(25.0, 20.0), Some(1));
}

#[test]
fn search_matches_case_insensitive_and_wraps_next_prev() {
    let sb = sandbox("search");
    let mut view = GuiState::with_model(fixture_state(&sb), &sb.state, "fake-model", CAP);
    for text in ["Alpha one", "beta ALPHA", "gamma", "alpha three"] {
        view.apply_event("a1", &EngineEvent::ToolResult { name: "x".into(), result: text.into() });
    }
    view.open_search();
    assert!(view.search_open);
    view.set_search_query("ALPHA".into());
    assert_eq!(view.search_matches(), vec![0, 1, 3]);
    assert_eq!(view.search_status(), "1/3");
    assert_eq!(view.current_match(), Some(0));

    view.next_search_match(1);
    assert_eq!(view.current_match(), Some(1));
    view.next_search_match(1);
    assert_eq!(view.current_match(), Some(3));
    view.next_search_match(1);
    assert_eq!(view.current_match(), Some(0));
    view.next_search_match(-1);
    assert_eq!(view.current_match(), Some(3));

    view.set_search_query("missing".into());
    assert_eq!(view.search_matches(), Vec::<usize>::new());
    assert_eq!(view.search_status(), "0/0");
    view.close_search();
    assert!(!view.search_open);
    assert!(view.search_query.is_empty());
    assert!(view.search_matches().is_empty());
}

#[test]
fn new_session_archives_current_and_next_turn_has_fresh_context() {
    let sb = sandbox("new-session");
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("first answer", Some("stop"))]),
        Reply::sse(&[text_frame("second answer", Some("stop"))]),
    ]);
    let state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    let (engine, rx) = Engine::new(config(&server.url, CAP), state, sb.state.clone());

    assert_eq!(engine.submit(&a1, "first prompt"), Ok(true));
    wait_done(&rx);
    let session = sb.state.join("sessions").join(format!("{}.jsonl", a1));
    assert!(!load_session_history(&sb.state, &a1).is_empty());
    assert!(session.exists());

    let archive = engine.new_session(&a1).unwrap();
    assert!(archive.ends_with("-1.jsonl"), "{}", archive);
    assert!(!session.exists());
    let archived = sb.state.join("sessions").join(format!("{}-1.jsonl", a1));
    assert!(archived.exists());
    assert!(load_session_history(&sb.state, &a1).is_empty());
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].session_file, session.display().to_string());

    assert_eq!(engine.submit(&a1, "second prompt"), Ok(true));
    wait_done(&rx);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let users: Vec<&str> = reqs[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str())
        .collect();
    assert_eq!(users, vec!["second prompt"]);
    assert!(!serde_json::to_string(&reqs[1]).unwrap().contains("first answer"));
    assert!(load_session_history(&sb.state, &a1).iter().any(|m| m.content.as_deref() == Some("second answer")));
}

#[test]
fn new_session_resets_cumulative_usage_and_allows_turn_under_budget() {
    let sb = sandbox("new-session-budget-reset");
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("after reset answer", Some("stop"))])]);
    let mut state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    {
        let a = &mut state.agents[0];
        a.prompt_tokens = 99_900;
        a.completion_tokens = 200;
        a.cached_tokens = 400;
        a.reported_cost = 0.123;
        a.last_tok_s = 42.5;
        a.token_ratio = 1.25;
    }
    let mut cfg = config(&server.url, CAP);
    cfg.max_session_tokens = 100_000;
    let (engine, rx) = Engine::new(cfg, state, sb.state.clone());

    assert_eq!(engine.submit(&a1, "over budget"), Ok(true));
    let events = wait_events(&rx);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Error(m) if m.contains("token budget exceeded"))),
        "{:?}", events);
    assert!(server.stream_requests().is_empty());

    assert!(engine.new_session(&a1).is_ok());
    let saved = load_state(&sb.state).unwrap();
    let a = saved.agents.iter().find(|a| a.id == a1).unwrap();
    assert_eq!(a.prompt_tokens, 0);
    assert_eq!(a.completion_tokens, 0);
    assert_eq!(a.cached_tokens, 0);
    assert_eq!(a.reported_cost, 0.0);
    assert_eq!(a.last_tok_s, 0.0);
    assert_eq!(a.token_ratio, 1.25);

    assert_eq!(engine.submit(&a1, "after reset"), Ok(true));
    let events = wait_events(&rx);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Done(t) if t == "after reset answer")),
        "{:?}", events);
    assert_eq!(server.stream_requests().len(), 1);
}

#[test]
fn new_session_emits_no_notice_and_shows_empty_overview_card() {
    let sb = sandbox("new-session-overview");
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("first answer", Some("stop"))])]);
    let state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    assert!(view.select_agent(&a1));
    let (engine, rx) = Engine::new(config(&server.url, CAP), state, sb.state.clone());

    assert_eq!(engine.submit(&a1, "first prompt"), Ok(true));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut turn_done = false;
    while Instant::now() < deadline && !turn_done {
        if let Ok((_, ev)) = rx.recv_timeout(Duration::from_millis(100)) {
            turn_done = matches!(ev, EngineEvent::Done(_) | EngineEvent::Error(_));
            view.apply_event(&a1, &ev);
        }
    }
    assert!(turn_done);
    for ev in drain(&rx) {
        view.apply_event(&a1, &ev);
    }
    view.reload_transcript(&a1);
    assert!(!view.transcript_lines().is_empty(), "turn must have transcript lines");

    let archive = engine.new_session(&a1).unwrap();
    assert!(archive.ends_with("-1.jsonl"));
    let events = drain(&rx);
    assert!(!events.iter().any(|e| matches!(e, EngineEvent::Notice(n) if n.contains("started new session"))),
        "new_session must not emit a Notice that blocks the overview card: {:?}", events);
    for ev in events {
        view.apply_event(&a1, &ev);
    }
    view.refresh_state(load_state(&sb.state).unwrap());
    view.reload_transcript(&a1);
    assert!(view.transcript_lines().is_empty(), "overview card requires empty transcript");

    let g = LayoutGeometry {
        sidebar_width: view.sidebar_width, header_height: HEADER_HEIGHT, row_height: ROW_HEIGHT,
        arrow_width: ARROW_WIDTH, row_count: view.rows.len(),
        input_top: 720.0 - STATUS_HEIGHT - view.input_row_height(),
        footer_top: 720.0 - STATUS_HEIGHT,
    };
    let info = inspect_at(&InspectRequest {
        view: &view, geometry: &g, x: 600.0, y: 200.0, width: 1280.0, height: 720.0,
        transcript_top: CARD_MARGIN + 1.0, transcript_scroll: 0.0,
    });
    assert_eq!(info.value["id"], "empty-state-panel");
    assert_eq!(info.value["label"], "No messages yet");
    assert_eq!(info.value["state"]["rows"].as_array().unwrap().len(), 7);
}

#[test]
fn new_session_rejects_busy_agent_and_lists_sessions_with_metadata() {
    let sb = sandbox("list-sessions");
    let server = FakeServer::start(vec![Reply::Delay(
        Duration::from_millis(300),
        sse_response(&[text_frame("hi", Some("stop"))]),
    )]);
    let state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    let (engine, rx) = Engine::new(config(&server.url, CAP), state, sb.state.clone());
    assert_eq!(engine.submit(&a1, "busy prompt"), Ok(true));
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().1, EngineEvent::Status("working".into()));
    assert!(engine.new_session(&a1).is_err());
    wait_done(&rx);
    let sessions_dir = sb.state.join("sessions");
    let cur = sessions_dir.join(format!("{}.jsonl", a1));
    let old = sessions_dir.join(format!("{}-1.jsonl", a1));
    fs::create_dir_all(&sessions_dir).unwrap();
    fs::write(&cur, format!("{}\n", serde_json::to_string(&vec![
        msg("user", Some("current hello\nmore details")),
        msg("assistant", Some("current reply")),
    ]).unwrap())).unwrap();
    fs::write(&old, format!("{}\n", serde_json::to_string(&vec![
        msg("user", Some("archived hello")),
    ]).unwrap())).unwrap();

    let list = engine.list_sessions(&a1).unwrap();
    assert_eq!(list.len(), 2, "{:?}", list);
    assert_eq!(list[0].name, format!("{}.jsonl", a1));
    assert_eq!(list[0].messages, 2);
    assert_eq!(list[0].preview, "current hello");
    assert_eq!(list[1].name, format!("{}-1.jsonl", a1));
    assert_eq!(list[1].messages, 1);
    assert_eq!(list[1].preview, "archived hello");

    assert_eq!(engine.use_session(&a1, &list[1].file), Ok(()));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].session_file, old.display().to_string());
    assert_eq!(load_session_history(&sb.state, &a1)[0].content.as_deref(), Some("archived hello"));
    let view = GuiState::with_model(saved, &sb.state, "fake-model", CAP);
    assert!(view.transcript_lines().iter().any(|l| l.text == "archived hello"));

    assert!(engine.use_session(&a1, "missing.jsonl").is_err());
    assert_eq!(engine.rename(&a1, "renamed-agent"), Ok(()));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].name, "renamed-agent");
    let view = GuiState::with_model(saved, &sb.state, "fake-model", CAP);
    assert!(format_tree_row(&view.rows[1], 0).contains("renamed-agent"));
    assert!(engine.rename(&a1, "  ").is_err());
}

#[test]
fn export_markdown_writes_sections_fenced_blocks_and_notice() {
    let sb = sandbox("export-md");
    let server = FakeServer::start(vec![]);
    let mut state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    state.agents[0].name = "worker export".into();
    let history = vec![
        msg("user", Some("please run a command")),
        Message {
            role: "assistant".into(),
            content: Some("running".into()),
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "bash".into(), arguments: "{\"command\":\"echo hi\"}".into() },
            }]),
            tool_call_id: None,
            name: None,
        },
        Message { role: "tool".into(), content: Some("hi".into()), tool_calls: None, tool_call_id: Some("c1".into()), name: Some("bash".into()) },
        msg("assistant", Some("done")),
    ];
    let line = serde_json::to_string(&history).unwrap();
    fs::write(sb.state.join("sessions").join(format!("{}.jsonl", a1)), format!("{}\n", line)).unwrap();
    let (engine, rx) = Engine::new(config(&server.url, CAP), state, sb.state.clone());

    let path = engine.export_markdown(&a1).unwrap();
    assert!(path.starts_with(sb.state.join("exports")));
    assert!(path.file_name().unwrap().to_string_lossy().starts_with("worker-export-"));
    assert_eq!(path.extension().unwrap(), "md");
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("# worker export"));
    assert!(content.contains("## user"));
    assert!(content.contains("please run a command"));
    assert!(content.contains("## assistant"));
    assert!(content.contains("done"));
    assert!(content.contains("## tool call: bash"));
    assert!(content.contains("```"));
    assert!(content.contains("echo hi"));
    assert!(content.contains("## tool result: bash"));
    assert!(content.contains("hi"));
    assert!(drain(&rx).iter().any(|e| matches!(e, EngineEvent::Notice(n) if n.contains(&path.display().to_string()))));
}

#[test]
fn gui_key_mapping_for_search_history_rename_export_copy_and_new_session() {
    let sb = sandbox("gui-keys-ext");
    let mut view = GuiState::with_model(fixture_state(&sb), &sb.state, "fake-model", DEFAULT_CONTEXT_CAP);
    assert_eq!(view.handle_key(ctrl("f")), Action::Redraw);
    assert!(view.search_open);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.search_open);
    assert_eq!(view.handle_key(key("/")), Action::Redraw);
    assert!(view.search_open);
    for c in "hello".chars() {
        view.handle_key(key(&c.to_string()));
    }
    assert_eq!(view.search_query, "hello");
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert_eq!(view.handle_key(key("p")), Action::Redraw);
    assert_eq!(view.handle_key(KeyInput { key: "enter".into(), control: false, alt: false, shift: true }), Action::Redraw);
    assert_eq!(view.handle_key(key("enter")), Action::Redraw);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.search_open);

    assert_eq!(view.handle_key(ctrl("n")), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(view.handle_key(key("e")), Action::Export { agent_id: "a1".into() });
    assert_eq!(view.handle_key(key("r")), Action::Redraw);
    assert_eq!(view.input, "root");
    assert!(view.in_input());
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert_eq!(view.input, "");
    assert_eq!(view.handle_key(key("h")), Action::OpenHistory { agent_id: "a1".into() });
    let sessions = vec![
        SessionInfo { file: "a1.jsonl".into(), name: "a1.jsonl".into(), messages: 2, preview: "current".into() },
        SessionInfo { file: "a1-1.jsonl".into(), name: "a1-1.jsonl".into(), messages: 1, preview: "old".into() },
    ];
    assert!(view.open_history(sessions));
    assert_eq!(view.history_selected_file().as_deref(), Some("a1.jsonl"));
    assert_eq!(view.handle_key(key("j")), Action::Redraw);
    assert_eq!(view.history_selected_file().as_deref(), Some("a1-1.jsonl"));
    assert_eq!(view.handle_key(key("enter")), Action::UseSession { agent_id: "a1".into(), file: "a1-1.jsonl".into() });
    assert!(!view.history_open);

    assert_eq!(view.handle_key(ctrl("c")), Action::Copy);
    assert_eq!(view.handle_key(ctrl("d")), Action::Quit);
    assert_eq!(view.handle_key(key("tab")), Action::Redraw);
    assert_eq!(view.focus, Focus::Input);
    assert_eq!(view.handle_key(key("/")), Action::Redraw);
    assert_eq!(view.input, "/");
}

#[test]
fn rename_prompt_enter_renames_and_search_excludes_input_focus() {
    let sb = sandbox("gui-rename-ext");
    let mut view = GuiState::with_model(fixture_state(&sb), &sb.state, "fake-model", CAP);
    assert_eq!(view.handle_key(key("r")), Action::Redraw);
    assert_eq!(view.input, "root");
    for _ in 0..4 {
        view.handle_key(key("backspace"));
    }
    for c in "lead".chars() {
        view.handle_key(key(&c.to_string()));
    }
    assert_eq!(view.handle_key(key("enter")), Action::Rename { agent_id: "a1".into(), name: "lead".into() });
    assert_eq!(view.input, "");
    assert!(!view.in_input());
}

#[test]
fn state_serialization_keeps_session_file_on_renamed_agent() {
    let sb = sandbox("state-session-file");
    let mut state = fixture_state(&sb);
    state.agents[0].name = "lead".into();
    save_state(&sb.state, &state).unwrap();
    let loaded = load_state(&sb.state).unwrap();
    assert_eq!(loaded.agents[0].name, "lead");
    assert_eq!(loaded.agents[0].session_file, state.agents[0].session_file);
    let _: PathBuf = sb.state.clone();
}
