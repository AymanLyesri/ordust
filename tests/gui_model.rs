use ordust::gui::model::{
    format_tree_row, hit_test, messages_to_lines, status_glyph, ClickTarget, EngineEvent, Focus,
    GuiState, KeyInput, LayoutGeometry, Message, State, TranscriptKind, TreeRow, Workspace,
};
use std::fs;
use std::path::PathBuf;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn agent(id: &str, name: &str, parent: Option<&str>, ws: &str, status: &str, created: u64) -> ordust::Agent {
    ordust::Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent.map(str::to_string),
        workspace: ws.into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: status.into(),
        session_file: format!("/tmp/ordust-scratch/sessions/{}.jsonl", id),
        created,
    }
}

fn fixture() -> State {
    State {
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into() },
            Workspace { id: "w2".into(), name: "other".into(), path: "/work/other".into() },
        ],
        agents: vec![
            agent("a1", "root-name", None, "w1", "done", 1),
            agent("a2", "kid-name", Some("a1"), "w1", "working", 2),
            agent("b1", "other-root", None, "w2", "error", 3),
        ],
    }
}

fn geom() -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width: 280.0,
        header_height: 36.0,
        row_height: 26.0,
        row_count: 5,
        input_top: 656.0,
        footer_top: 696.0,
    }
}

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

#[test]
fn sidebar_rows_show_workspaces_indented_agents_status_and_queued() {
    let state_dir = sandbox("gui-rows");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model");
    view.sync_queued([("a2".into(), 3)].into_iter().collect());

    assert_eq!(view.rows.len(), 5);
    assert!(matches!(&view.rows[0], TreeRow::Workspace(w) if w.id == "w1"));
    assert!(matches!(&view.rows[1], TreeRow::Agent { agent, depth: 0 } if agent.id == "a1"));
    assert!(matches!(&view.rows[2], TreeRow::Agent { agent, depth: 1 } if agent.id == "a2"));
    assert!(matches!(&view.rows[3], TreeRow::Workspace(w) if w.id == "w2"));
    assert!(matches!(&view.rows[4], TreeRow::Agent { agent, depth: 0 } if agent.id == "b1"));
    assert_eq!(view.selected_agent().unwrap().id, "a1");

    assert_eq!(status_glyph("working"), "⟳");
    assert_eq!(status_glyph("done"), "✓");
    assert_eq!(status_glyph("error"), "✗");
    assert_eq!(status_glyph("idle"), "○");
    let ws = format_tree_row(&view.rows[0], 0);
    assert_eq!(ws, "▸ proj (/work/proj)");
    let root = format_tree_row(&view.rows[1], 0);
    assert_eq!(root, "  ✓ root-name");
    let kid = format_tree_row(&view.rows[2], 3);
    assert_eq!(kid, "    ⟳ kid-name  3 queued");
    let err = format_tree_row(&view.rows[4], 0);
    assert_eq!(err, "  ✗ other-root");
}

#[test]
fn hit_test_and_click_focus_workspace_and_agent_rows() {
    let state_dir = sandbox("gui-hit");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model");
    let g = geom();

    assert_eq!(hit_test(20.0, 10.0, &g), ClickTarget::NewWorkspaceButton);
    assert_eq!(hit_test(20.0, 36.0 + 26.0 * 3.0 + 5.0, &g), ClickTarget::SidebarRow(3));
    assert_eq!(hit_test(20.0, 36.0 + 26.0 * 2.0 + 5.0, &g), ClickTarget::SidebarRow(2));
    assert_eq!(hit_test(400.0, 680.0, &g), ClickTarget::Input);
    assert_eq!(hit_test(400.0, 100.0, &g), ClickTarget::Content);
    assert_eq!(hit_test(20.0, 36.0 + 26.0 * 9.0, &g), ClickTarget::None);

    assert_eq!(view.click_target(ClickTarget::SidebarRow(3)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "b1");
    assert_eq!(view.selected, 4);
    assert_eq!(view.focus, Focus::Sidebar);

    assert_eq!(view.click_target(ClickTarget::SidebarRow(2)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a2");
    assert_eq!(view.selected, 2);

    assert_eq!(view.click_target(ClickTarget::SidebarRow(0)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a1");

    assert_eq!(view.click_target(ClickTarget::Input), ordust::gui::model::Action::Redraw);
    assert!(view.in_input());
    assert_eq!(view.click_target(ClickTarget::Content), ordust::gui::model::Action::Redraw);
    assert!(!view.in_input());
    assert_eq!(view.click_target(ClickTarget::NewWorkspaceButton), ordust::gui::model::Action::Redraw);
    assert!(view.in_input());
    assert_eq!(view.prompt_dir.as_deref(), Some(std::env::current_dir().unwrap().display().to_string().as_str()));
}

#[test]
fn input_flow_submit_new_workspace_and_esc_cancel() {
    let state_dir = sandbox("gui-input");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model");
    assert_eq!(view.click_target(ClickTarget::Input), ordust::gui::model::Action::Redraw);
    for c in "hello agent".chars() {
        view.handle_key(KeyInput { key: c.to_string(), control: false, alt: false, shift: false });
    }
    assert_eq!(view.input, "hello agent");
    let action = view.handle_key(key("enter"));
    assert_eq!(action, ordust::gui::model::Action::Submit {
        agent_id: "a1".into(),
        prompt: "hello agent".into(),
    });
    assert_eq!(view.input, "");

    view.start_new_workspace(&state_dir);
    assert_eq!(view.prompt_dir.as_deref(), Some(state_dir.display().to_string().as_str()));
    view.handle_key(key("backspace"));
    assert_eq!(view.input.len(), state_dir.display().to_string().len() - 1);
    for _ in 0..view.input.len() {
        view.handle_key(key("backspace"));
    }
    for c in "/tmp/ordust-scratch/new-ws".chars() {
        view.handle_key(KeyInput { key: c.to_string(), control: false, alt: false, shift: false });
    }
    let action = view.handle_key(key("enter"));
    assert_eq!(action, ordust::gui::model::Action::NewWorkspace {
        path: PathBuf::from("/tmp/ordust-scratch/new-ws"),
    });
    assert!(view.prompt_dir.is_none());
    assert_eq!(view.input, "");
    assert_eq!(view.focus, Focus::Sidebar);

    view.start_new_workspace(&state_dir);
    assert_eq!(view.handle_key(key("escape")), ordust::gui::model::Action::Redraw);
    assert!(view.prompt_dir.is_none());
    assert_eq!(view.input, "");
    assert_eq!(view.focus, Focus::Sidebar);
}

#[test]
fn transcript_lines_from_messages_and_events() {
    let state_dir = sandbox("gui-transcript");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model");
    let msgs = vec![
        Message { role: "system".into(), content: Some("hidden system".into()), tool_calls: None, tool_call_id: None, name: None },
        Message { role: "user".into(), content: Some("question".into()), tool_calls: None, tool_call_id: None, name: None },
        Message {
            role: "assistant".into(),
            content: Some("thinking".into()),
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() },
            }]),
            tool_call_id: None,
            name: None,
        },
        Message { role: "tool".into(), content: Some("file1".into()), tool_calls: None, tool_call_id: Some("c1".into()), name: Some("bash".into()) },
    ];
    let lines = messages_to_lines(&msgs);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].kind, TranscriptKind::User);
    assert_eq!(lines[0].text, "question");
    assert_eq!(lines[1].kind, TranscriptKind::Assistant);
    assert_eq!(lines[1].text, "thinking");
    assert_eq!(lines[2].kind, TranscriptKind::ToolCall);
    assert!(lines[2].text.starts_with("bash "));
    assert_eq!(lines[3].kind, TranscriptKind::ToolResult);
    assert_eq!(lines[3].text, "bash file1");

    view.apply_event("a1", &EngineEvent::TextDelta("ANSWER".into()));
    view.apply_event("a1", &EngineEvent::TextDelta(" CONTINUED".into()));
    view.apply_event("a1", &EngineEvent::Error("boom".into()));
    let live = view.transcript_lines();
    assert!(live.iter().any(|l| l.kind == TranscriptKind::Assistant && l.text == "ANSWER CONTINUED"), "{:?}", live);
    assert!(live.iter().any(|l| l.kind == TranscriptKind::Error && l.text == "boom"), "{:?}", live);
    assert!(view.status_line.contains("error"));
}

#[test]
fn keyboard_navigation_focus_and_bounded_scroll() {
    let state_dir = sandbox("gui-keys");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model");
    assert_eq!(view.handle_key(key("j")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a2");
    assert_eq!(view.handle_key(key("k")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a1");
    assert_eq!(view.handle_key(key("tab")), ordust::gui::model::Action::Redraw);
    assert!(view.in_input());
    assert_eq!(view.handle_key(key("q")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.input, "q");
    view.input.clear();
    assert_eq!(view.handle_key(key("tab")), ordust::gui::model::Action::Redraw);
    assert!(!view.in_input());
    assert_eq!(view.handle_key(key("q")), ordust::gui::model::Action::Quit);
    assert_eq!(view.handle_key(KeyInput { key: "c".into(), control: true, alt: false, shift: false }),
        ordust::gui::model::Action::Quit);

    for i in 0..10 {
        view.apply_event("a1", &EngineEvent::TextDelta(format!("a line {}", i)));
        view.apply_event("a1", &EngineEvent::ToolCall { name: "x".into(), arguments: "{}".into() });
    }
    assert_eq!(view.handle_key(key("pagedown")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.scroll, 5);
    assert_eq!(view.handle_key(key("pageup")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.scroll, 0);
    view.scroll_transcript(-5);
    assert_eq!(view.scroll, 0);
    for _ in 0..30 {
        view.handle_key(key("pagedown"));
    }
    let bound = view.transcript_lines().len();
    assert_eq!(view.scroll, bound, "scroll must stay bounded by transcript length");
}
