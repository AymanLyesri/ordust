use crate::common;

use common::{sandbox, FakeServer, Reply};
use ordust::gui::model::{
    hit_test, status_bar_text, wheel_scroll_lines, Action, ClickTarget, GuiState, InputAction,
    KeyInput, LayoutGeometry, Phase, TranscriptKind, TreeRow, LIVE_TOOL_OUTPUT_CAP,
    WORKSPACE_ADD_RIGHT, WORKSPACE_ADD_WIDTH,
};
use ordust::{load_state, save_state, Engine, EngineEvent, Message};
use std::fs;

const CAP: usize = 60_000;

fn geom(rows: usize) -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width: 300.0,
        header_height: 44.0,
        row_height: 30.0,
        arrow_width: 26.0,
        row_count: rows,
        input_top: 650.0,
        footer_top: 690.0,
    }
}

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn row_y(rows: &[TreeRow], idx: usize) -> f32 {
    let mut y = 44.0;
    for r in rows.iter().take(idx) {
        y += match r { TreeRow::Agent { .. } => 42.0, _ => 30.0 };
    }
    y + 5.0
}

fn two_ws_state() -> ordust::State {
    let mk = |id: &str, name: &str, wid: &str| ordust::Agent {
        id: id.into(), name: name.into(), parent_id: None, workspace: wid.into(),
        cwd: format!("/work/{}", name), status: "idle".into(),
        session_file: format!("/tmp/ordust-scratch/{}.jsonl", id), created: 1,
        prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
        pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    };
    ordust::State {
        ui: Default::default(),
        workspaces: vec![
            ordust::Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None, acceptance_cmd: None, verify: None },
            ordust::Workspace { id: "w2".into(), name: "other".into(), path: "/work/other".into(), system_prompt: None, acceptance_cmd: None, verify: None },
        ],
        agents: vec![mk("a1", "root", "w1"), mk("a2", "kid", "w1"), mk("b1", "other-root", "w2")],
    }
}

#[test]
fn wheel_delta_sign_is_inverted_for_content_scrolling() {
    assert_eq!(wheel_scroll_lines(-20.0), 1);
    assert_eq!(wheel_scroll_lines(20.0), -1);
    assert_eq!(wheel_scroll_lines(-60.0), 3);
    assert_eq!(wheel_scroll_lines(40.0), -2);
    assert_eq!(wheel_scroll_lines(-5.0), 0);

    let sb = sandbox("wheel-sign");
    let mut view = GuiState::with_model(two_ws_state(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    for i in 0..20 {
        view.apply_event("a1", &EngineEvent::Notice(format!("line {}", i)));
    }
    view.sync_transcript_list();
    assert!(view.is_following_output());
    view.user_scroll_output(wheel_scroll_lines(-60.0) as f32 * 20.0);
    assert!(view.is_following_output());
    view.user_scroll_output(wheel_scroll_lines(60.0) as f32 * 20.0);
    assert!(!view.is_following_output());
    let pinned = view.transcript_list.logical_scroll_top();
    view.user_scroll_output(20.0);
    assert!(!view.is_following_output());
    assert!(view.transcript_list.logical_scroll_top().item_ix >= pinned.item_ix);
    view.user_scroll_output(200.0);
    assert!(view.is_following_output());
    view.follow_output();
    assert!(view.is_following_output());
    let _ = gpui::px(1.0);
}

#[test]
fn thinking_and_live_tool_output_are_ephemeral_and_replace_cleanly() {
    let sb = sandbox("live-ephemeral");
    let mut state = two_ws_state();
    state.agents[0].status = "working".into();
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    let tokens_before = view.history_tokens.get("a1").copied().unwrap_or(0);

    view.apply_event("a1", &EngineEvent::Phase(Phase::Thinking));
    view.apply_event("a1", &EngineEvent::ThinkingDelta("checking ".into()));
    view.apply_event("a1", &EngineEvent::ThinkingDelta("context".into()));
    {
        let lines = &view.transcripts["a1"];
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, TranscriptKind::Thinking);
        assert_eq!(lines[0].text, "checking context");
    }
    assert_eq!(view.history_tokens.get("a1").copied().unwrap_or(0), tokens_before);

    view.apply_event("a1", &EngineEvent::ToolCall { name: "bash".into(), arguments: r#"{"command":"cargo test"}"#.into() });
    let tokens_after_call = view.history_tokens.get("a1").copied().unwrap_or(0);
    view.apply_event("a1", &EngineEvent::ToolOutput { name: "bash".into(), chunk: "running...".into() });
    view.apply_event("a1", &EngineEvent::ToolOutput { name: "bash".into(), chunk: " ok".into() });
    {
        let lines = &view.transcripts["a1"];
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].kind, TranscriptKind::ToolCall);
        assert_eq!(lines[2].kind, TranscriptKind::ToolOutput);
        assert_eq!(lines[2].text, "running... ok");
    }
    assert_eq!(view.history_tokens.get("a1").copied().unwrap_or(0), tokens_after_call);

    view.apply_event("a1", &EngineEvent::ToolResult { name: "bash".into(), result: "test result: ok".into() });
    {
        let lines = &view.transcripts["a1"];
        assert!(lines.iter().all(|l| l.kind != TranscriptKind::ToolOutput));
        assert_eq!(lines.iter().filter(|l| l.kind == TranscriptKind::ToolResult).count(), 1);
    }
    view.apply_event("a1", &EngineEvent::TextDelta("answer".into()));
    assert_eq!(view.transcripts["a1"].last().unwrap().kind, TranscriptKind::Assistant);
    assert!(view.transcripts["a1"].iter().any(|l| l.kind == TranscriptKind::Thinking));

    view.apply_event("a1", &EngineEvent::Done("answer".into()));
    assert!(view.transcripts["a1"].iter().all(|l| l.kind != TranscriptKind::Thinking));
    assert!(view.transcripts["a1"].iter().all(|l| l.kind != TranscriptKind::ToolOutput));
    assert!(!fs::read_to_string(sb.state.join("sessions/a1.jsonl")).unwrap_or_default().contains("checking context"));
}

#[test]
fn ephemeral_rows_clear_on_blocked_error_and_tool_output_is_bounded() {
    let sb = sandbox("live-ephemeral-cap");
    let mut state = two_ws_state();
    state.agents[0].status = "working".into();
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    view.apply_event("a1", &EngineEvent::ThinkingDelta("reasoning".into()));
    view.apply_event("a1", &EngineEvent::ToolCall { name: "bash".into(), arguments: "{}".into() });
    for _ in 0..40 {
        view.apply_event("a1", &EngineEvent::ToolOutput { name: "bash".into(), chunk: "x".repeat(500) });
    }
    let output = view.transcripts["a1"].iter().find(|l| l.kind == TranscriptKind::ToolOutput).unwrap();
    assert!(output.text.len() <= LIVE_TOOL_OUTPUT_CAP, "{}", output.text.len());
    view.apply_event("a1", &EngineEvent::Status("blocked".into()));
    assert!(view.transcripts["a1"].iter().all(|l| l.kind != TranscriptKind::Thinking && l.kind != TranscriptKind::ToolOutput));

    view.apply_event("a1", &EngineEvent::ThinkingDelta("again".into()));
    view.apply_event("a1", &EngineEvent::Error("boom".into()));
    assert!(view.transcripts["a1"].iter().all(|l| l.kind != TranscriptKind::Thinking && l.kind != TranscriptKind::ToolOutput));
}

fn slash_key(view: &mut GuiState, text: &str) -> Action {
    view.set_input(text.into());
    match view.handle_input_enter() {
        Some(InputAction::Slash(action)) => action,
        other => panic!("expected slash action for {}, got {:?}", text, other),
    }
}

#[test]
fn slash_commands_map_to_actions_and_status_without_sending() {
    let sb = sandbox("slash-actions");
    let srv = FakeServer::start(vec![Reply::sse(&[common::text_frame("unused", Some("stop"))])]);
    let state = two_ws_state();
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");

    assert_eq!(slash_key(&mut view, "/new"), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/clear"), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/compact"), Action::Compact { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/model fancy-model"),
        Action::SetModel { agent_id: "a1".into(), model: Some("fancy-model".into()) });
    assert_eq!(slash_key(&mut view, "/model default"),
        Action::SetModel { agent_id: "a1".into(), model: None });
    assert_eq!(slash_key(&mut view, "/model reset"),
        Action::SetModel { agent_id: "a1".into(), model: None });
    assert_eq!(slash_key(&mut view, "/model"), Action::Redraw);
    assert!(view.status_line.contains("model: deepseek-v4.1-flash"), "{}", view.status_line);
    assert_eq!(slash_key(&mut view, "/oops"), Action::Redraw);
    assert!(view.status_line.contains("unknown command /oops"), "{}", view.status_line);
    assert!(view.status_line.contains("/model <name>"), "{}", view.status_line);
    assert!(view.input.is_empty());
    assert!(srv.requests().is_empty());
    assert_eq!(view.handle_key(key("enter")), Action::Redraw);
}

#[test]
fn submit_still_sends_normal_prompts_and_set_model_updates_status_bar() {
    let sb = sandbox("slash-submit");
    let state = two_ws_state();
    let (engine, rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    view.set_input("hello world".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Submit { agent_id: "a1".into(), prompt: "hello world".into() }));
    assert_eq!(engine.set_model("a1", Some("fancy-model")).unwrap(), "fancy-model");
    let state2 = load_state(&sb.state).unwrap();
    view.refresh_state(state2);
    assert!(status_bar_text(&view).contains("fancy-model"), "{}", status_bar_text(&view));
    assert_eq!(engine.set_model("a1", None).unwrap(), "deepseek-v4.1-flash");
    view.refresh_state(load_state(&sb.state).unwrap());
    assert!(status_bar_text(&view).contains("deepseek-v4.1-flash"));
    drop(rx);
}

#[test]
fn plus_hit_test_adds_angel_agent_to_workspace() {
    let sb = sandbox("plus-add-agent");
    let state = two_ws_state();
    save_state(&sb.state, &state).unwrap();
    let (engine, _rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    let g = geom(view.rows.len());
    let x = g.sidebar_width - WORKSPACE_ADD_RIGHT - WORKSPACE_ADD_WIDTH / 2.0;

    assert_eq!(hit_test(x, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::WorkspaceAddAgentButton(0));
    assert_eq!(hit_test(x, row_y(&view.rows, 4), &g, &view.rows), ClickTarget::WorkspaceAddAgentButton(4));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::SidebarRow(0));
    assert_eq!(hit_test(10.0, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::ToggleCollapse(0));

    assert_eq!(view.click_target(ClickTarget::WorkspaceAddAgentButton(0)),
        Action::AddAgent { workspace_id: "w1".into() });
    assert_eq!(view.click_target(ClickTarget::WorkspaceAddAgentButton(4)),
        Action::AddAgent { workspace_id: "w2".into() });

    let first = engine.add_agent("w1").unwrap();
    assert_eq!(first.name, "angel");
    assert_eq!(first.profile, "angel");
    assert_eq!(first.status, "idle");
    assert_eq!(first.workspace, "w1");
    assert_eq!(first.cwd, "/work/proj");
    assert_eq!(first.parent_id, None);
    let second = engine.add_agent("w1").unwrap();
    assert_eq!(second.name, "angel-2");
    assert_eq!(second.profile, "angel");
    assert_eq!(second.status, "idle");
    let third = engine.add_agent("w2").unwrap();
    assert_eq!(third.name, "angel-3");
    let disk = load_state(&sb.state).unwrap();
    assert_eq!(disk.agents.len(), 6);
    assert!(disk.agents.iter().any(|a| a.id == first.id && a.status == "idle"));
    view.refresh_state(disk);
    assert!(view.select_agent(&first.id));
    assert_eq!(view.selected_agent().unwrap().profile, "angel");
    engine.remove_workspace("w2").unwrap();
    view.refresh_state(load_state(&sb.state).unwrap());
    view.remove_workspace_from_view("w2");
    assert!(view.state.workspaces.iter().all(|w| w.id != "w2"));
    assert!(view.state.agents.iter().all(|a| a.workspace != "w2"));
    assert_eq!(view.rows.len(), 5, "w1 row + its 4 agents");
}

#[test]
fn workspace_remove_confirm_via_keyboard_and_esc() {
    let sb = sandbox("plus-remove-confirm");
    let state = two_ws_state();
    save_state(&sb.state, &state).unwrap();
    let (engine, _rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    view.selected = 0;
    assert_eq!(view.handle_key(key("X")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove, None);
    assert!(view.status_line.is_empty());

    assert_eq!(view.handle_key(key("X")), Action::Redraw);
    assert_eq!(view.handle_key(key("y")), Action::RemoveWorkspace { workspace_id: "w1".into() });
    engine.remove_workspace("w1").unwrap();
    view.refresh_state(load_state(&sb.state).unwrap());
    view.remove_workspace_from_view("w1");
    assert_eq!(view.state.agents.len(), 1);
    assert_eq!(view.state.agents[0].id, "b1");
    assert_eq!(view.state.workspaces.len(), 1);
}

#[test]
fn external_reload_follows_selected_new_messages_without_yanking_pinned_scroll() {
    let sb = sandbox("reload-follow");
    let mut state = two_ws_state();
    for a in &mut state.agents {
        a.session_file = sb.state.join("sessions").join(format!("{}.jsonl", a.id)).display().to_string();
    }
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    assert!(view.select_agent("a1"));
    assert!(view.is_following_output());

    let b1_line = serde_json::to_string(&[Message { role: "user".into(), content: Some("from worker".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None }]).unwrap();
    fs::write(sb.state.join("sessions/b1.jsonl"), format!("{}\n", b1_line)).unwrap();
    view.reload_transcript("b1");
    assert!(view.is_following_output(), "non-selected reload must not force follow state");
    assert_eq!(view.transcript_list.item_count(), 0);
    assert!(view.transcript_lines().is_empty());

    view.apply_event("a1", &EngineEvent::TextDelta("hi".into()));
    view.sync_transcript_list();
    assert_eq!(view.transcript_list.item_count(), 1);
    assert!(view.is_following_output());

    view.user_scroll_output(-1000.0);
    assert!(!view.is_following_output());
    let pinned = view.transcript_list.logical_scroll_top();
    let a1_line = serde_json::to_string(&[Message { role: "user".into(), content: Some("later external".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None }]).unwrap();
    fs::write(sb.state.join("sessions/a1.jsonl"), format!("{}\n", a1_line)).unwrap();
    view.reload_transcript("a1");
    assert!(!view.is_following_output(), "external reload must not yank a pinned transcript");
    assert_eq!(view.transcript_list.logical_scroll_top(), pinned);
    assert_eq!(view.transcript_lines().last().unwrap().text, "later external");

    fs::write(sb.state.join("sessions/b1.jsonl"), format!("{}\n{}\n", b1_line, b1_line)).unwrap();
    view.reload_transcript("b1");
    assert!(!view.is_following_output());
    assert_eq!(view.transcript_list.logical_scroll_top(), pinned);

    view.follow_output();
    assert!(view.is_following_output());
    fs::write(sb.state.join("sessions/a1.jsonl"), format!("{}\n{}\n", a1_line, a1_line)).unwrap();
    view.reload_transcript("a1");
    assert!(view.is_following_output(), "following reload must reach bottom");
    assert_eq!(view.transcript_list.logical_scroll_top().item_ix, view.transcript_list.item_count());
}

#[test]
fn keyboard_x_y_n_confirm_still_works() {
    let sb = sandbox("minus-keyboard");
    let mut view = GuiState::with_model(two_ws_state(), &sb.state, "fake-model", CAP);
    view.selected = 0;
    assert_eq!(view.handle_key(key("X")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove, None);
}
