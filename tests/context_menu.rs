mod common;
use common::*;
use ordust::gui::model::{
    Action, ContextItem, ContextMenu, GuiState, KeyInput, TreeRow, CONTEXT_MENU_HINT_HEIGHT,
    CONTEXT_MENU_PAD, CONTEXT_MENU_ROW_HEIGHT, CONTEXT_MENU_WIDTH,
};
use ordust::{load_session_history, save_state, EngineEvent, Message, State};
use std::sync::mpsc::Receiver;

const CAP: usize = 60_000;
const W: f32 = 900.0;
const H: f32 = 600.0;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn item(label: &str, enabled: bool, action: Action) -> ContextItem {
    ContextItem { label: label.into(), enabled, destructive: label == "Delete", action }
}

fn drain(rx: &Receiver<(String, EngineEvent)>) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Ok((_, ev)) = rx.try_recv() {
        events.push(ev);
    }
    events
}

#[test]
fn context_menu_open_navigation_selection_escape_and_click_outside() {
    let mut menu = ContextMenu::default();
    assert!(!menu.is_open());
    menu.open(
        880.0,
        580.0,
        vec![
            item("First", true, Action::CopyText("first".into())),
            item("Disabled", false, Action::CopyText("nope".into())),
            item("Last", true, Action::CopyText("last".into())),
        ],
        "↑↓ Enter Esc",
    );
    assert!(menu.is_open());
    assert_eq!(menu.selected, 0);
    assert_eq!(menu.hit_test(20.0, 20.0, W, H), None);
    let (x, y) = menu.rect(W, H);
    assert!(x + CONTEXT_MENU_WIDTH <= W);
    assert!(y + menu.height() <= H);

    menu.move_selection(1);
    assert_eq!(menu.selected, 2);
    menu.move_selection(1);
    assert_eq!(menu.selected, 0);
    menu.move_selection(-1);
    assert_eq!(menu.selected, 2);

    let row_y = y + CONTEXT_MENU_PAD + CONTEXT_MENU_ROW_HEIGHT * 2.0 + 4.0;
    assert_eq!(menu.hit_test(x + 20.0, row_y, W, H), Some(2));
    assert_eq!(menu.hit_test(x + 20.0, y + CONTEXT_MENU_PAD + CONTEXT_MENU_ROW_HEIGHT + 4.0, W, H), None);
    assert!(menu.hint.contains("↑↓"));
    assert!(menu.height() > CONTEXT_MENU_HINT_HEIGHT);

    assert!(!menu.click_outside(x + 10.0, row_y, W, H));
    assert!(menu.is_open());
    assert_eq!(menu.enter(), Some(Action::CopyText("last".into())));
    assert!(!menu.is_open());

    menu.open(10.0, 10.0, vec![item("Only", true, Action::Copy)], "hint");
    assert!(menu.escape());
    assert!(!menu.is_open());
    assert!(!menu.escape());

    menu.open(10.0, 10.0, vec![item("Only", true, Action::Copy)], "hint");
    assert!(menu.click_outside(500.0, 300.0, W, H));
    assert!(!menu.is_open());
}

#[test]
fn workspace_right_click_delete_arms_existing_confirm_flow() {
    let sb = sandbox("ctxmenu-ws");
    let mut view = GuiState::with_model(fixture_state(&sb), &sb.state, "fake-model", CAP);
    assert!(matches!(view.rows.first(), Some(TreeRow::Workspace { .. })));
    assert!(view.open_workspace_context_menu(0, 120.0, 60.0));
    assert!(view.context_menu.is_open());
    assert_eq!(view.context_menu.items.len(), 1);
    assert_eq!(view.context_menu.items[0].label, "Delete");
    assert!(view.context_menu.items[0].destructive);
    assert_eq!(view.context_menu.selected, 0);

    let action = view.handle_key(key("enter"));
    assert_eq!(action, Action::WorkspaceDelete { workspace_id: "w1".into() });
    assert!(!view.context_menu.is_open());

    let next = view.start_workspace_remove_for("w1");
    assert_eq!(next, Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert!(view.workspace_remove_prompt().unwrap().contains("y/n"));
    assert_eq!(view.state.workspaces.len(), 1);
    assert_eq!(view.handle_key(key("y")), Action::RemoveWorkspace { workspace_id: "w1".into() });

    view.open_workspace_context_menu(0, 120.0, 60.0);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.context_menu.is_open());
}

#[test]
fn agent_kebab_and_right_click_open_close_agent_menu_without_changing_selection() {
    use ordust::gui::model::{hit_test, AGENT_MENU_RIGHT, AGENT_MENU_WIDTH, AGENT_ROW_HEIGHT, ARROW_WIDTH, HEADER_HEIGHT, ROW_HEIGHT};
    let sb = sandbox("ctxmenu-agent");
    let mut state = fixture_state(&sb);
    state.agents.push(agent("a2", "kid", &sb.root, &sb.state));
    state.agents[1].parent_id = Some("a1".into());
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    let g = ordust::gui::model::LayoutGeometry {
        sidebar_width: 300.0,
        header_height: HEADER_HEIGHT,
        row_height: ROW_HEIGHT,
        arrow_width: ARROW_WIDTH,
        row_count: view.rows.len(),
        input_top: 650.0,
        footer_top: 690.0,
    };
    let menu_x = g.sidebar_width - AGENT_MENU_RIGHT - AGENT_MENU_WIDTH / 2.0;
    let row_top = |rows: &[TreeRow], idx: usize| -> f32 {
        HEADER_HEIGHT + rows.iter().take(idx).map(|r| match r {
            TreeRow::Agent { .. } => AGENT_ROW_HEIGHT,
            _ => ROW_HEIGHT,
        }).sum::<f32>()
    };
    let child_idx = view.rows.iter().position(|r| matches!(r, TreeRow::Agent { agent, .. } if agent.id == "a2")).unwrap();
    let parent_idx = view.rows.iter().position(|r| matches!(r, TreeRow::Agent { agent, .. } if agent.id == "a1")).unwrap();
    view.select_agent("a1");
    let selected_before = view.selected;

    for idx in [parent_idx, child_idx] {
        let y = row_top(&view.rows, idx) + AGENT_ROW_HEIGHT / 2.0;
        assert_eq!(hit_test(menu_x, y, &g, &view.rows), ordust::gui::model::ClickTarget::AgentMenu(idx));
        assert_eq!(hit_test(100.0, y, &g, &view.rows), ordust::gui::model::ClickTarget::SidebarRow(idx));
        assert_eq!(view.click_target(ordust::gui::model::ClickTarget::AgentMenu(idx)), Action::Redraw);
        assert_eq!(view.selected, selected_before, "kebab must not change selection");
        assert!(view.context_menu.is_open());
        assert_eq!(view.context_menu.items.len(), 1);
        assert_eq!(view.context_menu.items[0].label, "Close agent");
        assert!(view.context_menu.items[0].destructive);
        assert_eq!(view.context_menu.items[0].action, Action::Remove { agent_id: if idx == parent_idx { "a1" } else { "a2" }.into() });
        assert!(view.context_menu.hint.contains("Esc"));
        assert_eq!(view.handle_key(key("down")), Action::Redraw);
        assert_eq!(view.handle_key(key("enter")), Action::Remove { agent_id: if idx == parent_idx { "a1" } else { "a2" }.into() });
        assert!(!view.context_menu.is_open());
    }

    assert!(view.open_agent_context_menu(child_idx, menu_x, row_top(&view.rows, child_idx) + 6.0));
    assert_eq!(view.context_menu.items[0].action, Action::Remove { agent_id: "a2".into() });
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.context_menu.is_open());
}

#[test]
fn message_right_click_revert_maps_every_line_of_a_message() {
    let sb = sandbox("ctxmenu-lines");
    let history = vec![
        msg("user", Some("first question")),
        Message {
            role: "assistant".into(),
            content: Some("calling tool".into()),
            tool_calls: Some(vec![ordust::ToolCall {
                id: "call-1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "bash".into(), arguments: "{\"command\":\"echo hi\"}".into() },
            }]),
            tool_call_id: None,
            name: None,
            reasoning: None, images: None,
        },
        msg("tool", Some("hi")),
        msg("assistant", Some("final answer")),
    ];
    write_session(&sb, &history);
    let state = State {
        agents: vec![agent("a1", "root", &sb.root, &sb.state)],
        ..fixture_state(&sb)
    };
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    let lines = view.transcript_lines();
    assert_eq!(lines.len(), 5);

    let lines = view.transcript_lines();
    for (line, expected_msg) in [(0, 0), (1, 1), (2, 1), (3, 2), (4, 3)] {
        assert_eq!(view.transcript_message_index("a1", line), Some(expected_msg));
        assert!(view.open_transcript_context_menu(line, 400.0, 120.0));
        assert_eq!(view.context_menu.items.len(), 2);
        assert_eq!(view.context_menu.items[0].label, "Copy");
        assert!(view.context_menu.items[0].enabled);
        assert_eq!(view.context_menu.items[0].action, Action::CopyText(lines[line].text.clone()));
        assert_eq!(view.context_menu.items[1].label, "Revert");
        assert!(view.context_menu.items[1].enabled);
        assert_eq!(view.handle_key(key("down")), Action::Redraw);
        assert_eq!(view.context_menu.selected, 1);
        assert_eq!(view.handle_key(key("enter")), Action::RevertBefore { agent_id: "a1".into(), message_index: expected_msg });
        assert!(!view.context_menu.is_open());
    }

    view.apply_event("a1", &EngineEvent::Notice("compacted 3 messages".into()));
    let notice_line = view.transcript_lines().len() - 1;
    assert!(view.open_transcript_context_menu(notice_line, 400.0, 120.0));
    assert_eq!(view.context_menu.items[0].label, "Copy");
    assert!(view.context_menu.items[0].enabled);
    assert_eq!(view.context_menu.items[1].label, "Revert");
    assert!(!view.context_menu.items[1].enabled);
    assert_eq!(view.context_menu.choose(1), None);
    assert!(view.open_transcript_context_menu(notice_line, 400.0, 120.0));
    assert_eq!(view.handle_key(key("enter")), Action::CopyText("compacted 3 messages".into()));
}

#[test]
fn engine_revert_before_persists_valid_snapshot_and_refuses_active_agents() {
    let sb = sandbox("ctxmenu-engine");
    let server = FakeServer::start(vec![]);
    let state = fixture_state(&sb);
    let a1 = state.agents[0].id.clone();
    let (engine, rx) = Engine::new(config(&server.url, CAP), state.clone(), sb.state.clone());
    let history = vec![
        msg("user", Some("step one")),
        msg("assistant", Some("reply one")),
        msg("user", Some("step two")),
        msg("assistant", Some("reply two")),
    ];
    write_session(&sb, &history);
    assert_eq!(load_session_history(&sb.state, &a1).len(), 4);

    let notice = engine.revert_before(&a1, 2).unwrap();
    assert!(notice.starts_with("reverted to before"), "{}", notice);
    assert!(notice.contains("step two"), "{}", notice);
    let after = load_session_history(&sb.state, &a1);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].content.as_deref(), Some("step one"));
    assert_eq!(after[1].content.as_deref(), Some("reply one"));
    let events = drain(&rx);
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Notice(t) if t == &notice)));

    let session = sb.state.join("sessions").join(format!("{}.jsonl", a1));
    let raw = fs::read_to_string(&session).unwrap();
    assert!(serde_json::from_str::<Vec<Message>>(raw.lines().last().unwrap()).is_ok());

    {
        let mut st = engine.rt.state.lock().unwrap();
        st.agents[0].status = "working".into();
    }
    assert!(engine.revert_before(&a1, 1).is_err());
    {
        let mut st = engine.rt.state.lock().unwrap();
        st.agents[0].status = "blocked".into();
        st.agents[0].pending_question = Some("question".into());
    }
    assert!(engine.revert_before(&a1, 1).is_err());
    {
        let mut st = engine.rt.state.lock().unwrap();
        st.agents[0].status = "idle".into();
        st.agents[0].pending_question = None;
    }
    engine.rt.active.lock().unwrap().insert(a1.clone());
    assert!(engine.revert_before(&a1, 1).is_err());
    engine.rt.active.lock().unwrap().remove(&a1);
    assert_eq!(load_session_history(&sb.state, &a1).len(), 2);
}

fn fixture_state(sb: &Sandbox) -> State {
    state_with(&sb.root, &sb.state)
}

fn write_session(sb: &Sandbox, history: &[Message]) {
    let path = sb.state.join("sessions").join("a1.jsonl");
    fs::write(&path, format!("{}\n", serde_json::to_string(history).unwrap())).unwrap();
    save_state(&sb.state, &state_with(&sb.root, &sb.state)).unwrap();
}
