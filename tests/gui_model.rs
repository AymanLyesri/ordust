use ordust::gui::model::{
    compact_path, context_tokens, format_tree_row, hit_test, messages_to_lines,
    needs_attention, question_key_captures, status_bar_text, status_glyph, tree_detail_line,
    tree_waiting_text, AGENT_ROW_HEIGHT, ClickTarget, EngineEvent, Focus, GuiState, KeyInput,
    LayoutGeometry, Message, State, TranscriptKind, TreeRow, Workspace, WAITING_GLYPH,
};
use std::fs;
use std::path::PathBuf;

const CAP: usize = 60_000;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn agent(id: &str, name: &str, parent: Option<&str>, ws: &str, status: &str, created: u64, cwd: &str) -> ordust::Agent {
    ordust::Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent.map(str::to_string),
        workspace: ws.into(),
        cwd: cwd.into(),
        status: status.into(),
        session_file: format!("/tmp/ordust-scratch/sessions/{}.jsonl", id),
        created,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    }
}

fn fixture() -> State {
    State {
        ui: Default::default(),
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None, acceptance_cmd: None, verify: None },
            Workspace { id: "w2".into(), name: "other".into(), path: "/work/other".into(), system_prompt: None, acceptance_cmd: None, verify: None },
        ],
        agents: vec![
            agent("a1", "root-name", None, "w1", "done", 1, "/work/proj"),
            agent("a2", "kid-name", Some("a1"), "w1", "working", 2, "/work/proj"),
            agent("b1", "other-root", None, "w2", "error", 3, "/work/other"),
        ],
    }
}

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
        y += match r { TreeRow::Agent { .. } => AGENT_ROW_HEIGHT, _ => 30.0 };
    }
    y + 5.0
}

#[test]
fn sidebar_rows_show_workspaces_indented_agents_status_and_queued() {
    let state_dir = sandbox("gui-rows");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    view.sync_queued([("a2".into(), 3)].into_iter().collect());

    assert_eq!(view.rows.len(), 6);
    assert!(matches!(&view.rows[0], TreeRow::Workspace { workspace, collapsed: false, agent_count: 2 } if workspace.id == "w1"));
    assert!(matches!(&view.rows[1], TreeRow::Agent { agent, depth: 0, .. } if agent.id == "a1"));
    assert!(matches!(&view.rows[2], TreeRow::Agent { agent, depth: 1, .. } if agent.id == "a2"));
    assert!(matches!(&view.rows[3], TreeRow::Gap));
    assert!(matches!(&view.rows[4], TreeRow::Workspace { workspace, collapsed: false, agent_count: 1 } if workspace.id == "w2"));
    assert!(matches!(&view.rows[5], TreeRow::Agent { agent, depth: 0, .. } if agent.id == "b1"));
    assert_eq!(view.selected_agent().unwrap().id, "a1");

    assert_eq!(status_glyph("working"), "●");
    assert_eq!(status_glyph("done"), "✓");
    assert_eq!(status_glyph("error"), "✗");
    assert_eq!(status_glyph("idle"), "○");
    assert_eq!(status_glyph("blocked"), "?");
    assert_eq!(status_glyph("unknown"), "◌");
    assert_eq!(needs_attention("error"), Some("error"));
    assert_eq!(needs_attention("blocked"), Some("needs you"));
    assert_eq!(needs_attention("idle"), None);
    assert_eq!(needs_attention("working"), None);
    assert_eq!(needs_attention("done"), None);
    assert_eq!(format_tree_row(&view.rows[0], 0), "▾ proj (2)");
    assert_eq!(format_tree_row(&view.rows[1], 0), format!("{} root-name", WAITING_GLYPH));
    assert_eq!(tree_waiting_text(&view.rows[1]), Some("waiting on 1 child"));
    assert_eq!(format_tree_row(&view.rows[2], 3), "● kid-name  3 queued");
    assert_eq!(format_tree_row(&view.rows[5], 0), "✗ other-root  error");
    assert_eq!(tree_detail_line(&view.rows[1]).unwrap(), "proj");
    assert_eq!(tree_detail_line(&view.rows[2]).unwrap(), "proj");
    assert_eq!(tree_detail_line(&view.rows[0]), None);
}

#[test]
fn collapse_expand_hides_and_shows_child_rows_and_updates_selection() {
    let state_dir = sandbox("gui-collapse");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    view.select_agent("a2");
    assert_eq!(view.selected, 2);

    view.toggle_collapse("w1");
    assert_eq!(view.rows.len(), 4);
    assert!(matches!(&view.rows[0], TreeRow::Workspace { workspace, collapsed: true, agent_count: 2 } if workspace.id == "w1"));
    assert!(matches!(&view.rows[1], TreeRow::Gap));
    assert!(matches!(&view.rows[2], TreeRow::Workspace { workspace, .. } if workspace.id == "w2"));
    assert!(matches!(&view.rows[3], TreeRow::Agent { agent, .. } if agent.id == "b1"));
    assert_eq!(format_tree_row(&view.rows[0], 0), "▸ proj (2)");
    assert_eq!(view.selected, 0, "selection must fall back to collapsed workspace row");
    assert!(view.selected_agent().is_none());

    view.toggle_collapse("w1");
    assert_eq!(view.rows.len(), 6);
    assert!(matches!(&view.rows[0], TreeRow::Workspace { collapsed: false, .. }));

    view.select_agent("a2");
    assert_eq!(view.handle_key(key("left")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.rows.len(), 4);
    assert_eq!(view.selected, 0);
    assert_eq!(view.handle_key(key("right")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.rows.len(), 6);
    assert!(matches!(&view.rows[2], TreeRow::Agent { agent, .. } if agent.id == "a2"));
}

#[test]
fn hit_test_and_click_follows_collapsed_rows_and_arrow_zone() {
    let state_dir = sandbox("gui-hit");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    let g = geom(view.rows.len());

    assert_eq!(hit_test(20.0, 10.0, &g, &view.rows), ClickTarget::NewWorkspaceButton);
    assert_eq!(hit_test(10.0, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::ToggleCollapse(0));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 4), &g, &view.rows), ClickTarget::SidebarRow(4));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 2), &g, &view.rows), ClickTarget::SidebarRow(2));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 3), &g, &view.rows), ClickTarget::None);
    assert_eq!(hit_test(400.0, 670.0, &g, &view.rows), ClickTarget::Input);
    assert_eq!(hit_test(400.0, 100.0, &g, &view.rows), ClickTarget::Content);
    assert_eq!(hit_test(100.0, 44.0 + 30.0 * 15.0, &g, &view.rows), ClickTarget::None);

    assert_eq!(view.click_target(ClickTarget::SidebarRow(4)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "b1");
    assert_eq!(view.selected, 5);
    assert_eq!(view.focus, Focus::Sidebar);

    assert_eq!(view.click_target(ClickTarget::SidebarRow(2)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a2");

    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(0)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.rows.len(), 4);
    let g2 = geom(view.rows.len());
    assert_eq!(hit_test(100.0, row_y(&view.rows, 2), &g2, &view.rows), ClickTarget::SidebarRow(2));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 4), &g2, &view.rows), ClickTarget::None);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(2)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "b1");
    assert_eq!(view.click_target(ClickTarget::SidebarRow(0)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(0)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(0)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a1");

    assert_eq!(view.click_target(ClickTarget::Input), ordust::gui::model::Action::Redraw);
    assert!(view.in_input());
    assert_eq!(view.click_target(ClickTarget::Content), ordust::gui::model::Action::Redraw);
    assert!(!view.in_input());
    assert_eq!(view.click_target(ClickTarget::NewWorkspaceButton), ordust::gui::model::Action::PickFolder);
    assert!(!view.in_input());
    view.start_new_workspace(&std::env::current_dir().unwrap());
    assert!(view.in_input());
    assert_eq!(view.prompt_dir.as_deref(), Some(std::env::current_dir().unwrap().display().to_string().as_str()));
}

#[test]
fn input_flow_submit_new_workspace_and_esc_cancel() {
    let state_dir = sandbox("gui-input");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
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
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    let msgs = vec![
        Message { role: "system".into(), content: Some("hidden system".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None },
        Message { role: "user".into(), content: Some("question".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None },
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
            reasoning: None, images: None,
        },
        Message { role: "tool".into(), content: Some("file1".into()), tool_calls: None, tool_call_id: Some("c1".into()), name: Some("bash".into()), reasoning: None, images: None },
    ];
    assert!(context_tokens(&msgs) > 0);
    let lines = messages_to_lines(&msgs);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].kind, TranscriptKind::User);
    assert_eq!(lines[0].text, "question");
    assert_eq!(lines[1].kind, TranscriptKind::Assistant);
    assert_eq!(lines[1].text, "thinking");
    assert_eq!(lines[2].kind, TranscriptKind::ToolCall);
    assert_eq!(lines[2].text, "bash ls");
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
fn auto_follow_sticks_to_newest_until_user_scrolls_up() {
    let state_dir = sandbox("gui-follow");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    assert!(view.is_following_output());
    assert_eq!(view.transcript_list.item_count(), 0);
    for i in 0..4 {
        view.apply_event("a1", &EngineEvent::TextDelta(format!("line {}", i)));
        view.apply_event("a1", &EngineEvent::ToolCall { name: "x".into(), arguments: "{}".into() });
    }
    view.sync_transcript_list();
    assert_eq!(view.transcript_lines().len(), 8);
    assert_eq!(view.transcript_list.item_count(), 8);
    assert_eq!(view.transcript_sync.splices, 1);
    assert!(view.is_following_output());

    view.user_scroll_output(-300.0);
    assert!(!view.is_following_output(), "scrolling up must disengage auto-follow");
    let pinned = view.transcript_list.logical_scroll_top();
    view.apply_event("a1", &EngineEvent::TextDelta("MORE".into()));
    view.sync_transcript_list();
    assert_eq!(view.transcript_list.item_count(), 9);
    assert!(view.transcript_sync.splices >= 2);
    assert_eq!(view.transcript_list.logical_scroll_top(), pinned, "pinned scroll must not jump");
    assert!(!view.is_following_output());

    view.follow_output();
    assert!(view.is_following_output(), "returning to bottom re-engages auto-follow");
    view.apply_event("a1", &EngineEvent::TextDelta("LATEST".into()));
    view.sync_transcript_list();
    assert_eq!(view.transcript_list.item_count(), 9);
    assert!(view.transcript_sync.remeasures >= 1);
    assert!(view.is_following_output());
    assert!(view.transcript_lines().last().unwrap().text.contains("LATEST"));
}

#[test]
fn status_bar_text_reports_model_status_context_queued_and_cwd() {
    let state_dir = sandbox("gui-status");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", 400);
    view.sync_queued([("a2".into(), 2)].into_iter().collect());
    view.select_agent("a2");
    let before = view.context_usage().0;
    view.apply_event("a2", &EngineEvent::TextDelta("hello world".into()));
    assert!(view.context_usage().0 > before);
    let text = status_bar_text(&view);
    assert!(text.contains("deepseek-v4.1-flash"), "{}", text);
    assert!(text.contains("working"), "{}", text);
    assert!(text.contains("ctx "), "{}", text);
    assert!(text.contains("/400"), "{}", text);
    assert!(text.contains("2 queued"), "{}", text);
    assert!(text.contains("/work/proj"), "{}", text);
    assert!(!text.contains('\n'), "status bar must be single-line");

    let long = state_dir.join("a".repeat(40)).join("b".repeat(40));
    let compact = compact_path(&long.display().to_string(), 40);
    assert!(compact.len() <= 41 && compact.ends_with('…'), "{}", compact);
}

#[test]
fn question_key_opens_help_only_from_sidebar_and_types_in_input() {
    assert!(question_key_captures(false));
    assert!(!question_key_captures(true));
    let state_dir = sandbox("gui-question");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    assert!(!view.in_input());
    assert_eq!(view.handle_key(key("?")), ordust::gui::model::Action::Redraw);
    assert!(view.help_open);
    assert_eq!(view.handle_key(key("?")), ordust::gui::model::Action::Redraw);
    assert!(!view.help_open);
    view.toggle_focus();
    assert!(view.in_input());
    assert_eq!(view.handle_key(key("?")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.input, "?");
    assert!(!view.help_open);
}

#[test]
fn keyboard_navigation_focus_and_bounded_scroll() {
    let state_dir = sandbox("gui-keys");
    let mut view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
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
        ordust::gui::model::Action::Copy);
    assert_eq!(view.handle_key(KeyInput { key: "d".into(), control: true, alt: false, shift: false }),
        ordust::gui::model::Action::Quit);

    for i in 0..10 {
        view.apply_event("a1", &EngineEvent::TextDelta(format!("a line {}", i)));
        view.apply_event("a1", &EngineEvent::ToolCall { name: "x".into(), arguments: "{}".into() });
    }
    view.sync_transcript_list();
    view.pin_output();
    assert!(!view.is_following_output());
    assert_eq!(view.handle_key(key("pagedown")), ordust::gui::model::Action::PageDown);
    assert_eq!(view.handle_key(key("pageup")), ordust::gui::model::Action::PageUp);
    for _ in 0..30 {
        view.handle_key(key("pagedown"));
    }
    let bound = view.transcript_lines().len();
    assert_eq!(view.transcript_list.item_count(), bound);
}

#[test]
fn startup_selects_first_agent_and_restores_session_transcript() {
    let state_dir = sandbox("gui-startup");
    fs::create_dir_all(state_dir.join("sessions")).unwrap();
    let older = vec![Message { role: "user".into(), content: Some("old prompt".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None }];
    let latest = vec![
        Message { role: "user".into(), content: Some("resume me".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None },
        Message {
            role: "assistant".into(),
            content: Some("running tool".into()),
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "bash".into(), arguments: "{\"command\":\"echo hi\"}".into() },
            }]),
            tool_call_id: None,
            name: None,
            reasoning: None, images: None,
        },
        Message { role: "tool".into(), content: Some("hi".into()), tool_calls: None, tool_call_id: Some("c1".into()), name: Some("bash".into()), reasoning: None, images: None },
    ];
    let jsonl = format!("{}\n{}\n{{broken\n", serde_json::to_string(&older).unwrap(), serde_json::to_string(&latest).unwrap());
    fs::write(state_dir.join("sessions").join("a1.jsonl"), jsonl).unwrap();

    let view = GuiState::with_model(fixture(), &state_dir, "fake-model", CAP);
    assert_eq!(view.selected_agent().unwrap().id, "a1");
    let lines = view.transcript_lines();
    assert_eq!(lines.len(), 4, "{:?}", lines);
    assert!(lines.iter().any(|l| l.kind == TranscriptKind::User && l.text == "resume me"));
    assert!(lines.iter().any(|l| l.kind == TranscriptKind::ToolCall && l.text == "bash echo hi"));
    assert!(lines.iter().any(|l| l.kind == TranscriptKind::ToolResult && l.text == "bash hi"));
    assert_eq!(view.context_usage().0, context_tokens(&latest));
    assert!(matches!(&view.rows[0], TreeRow::Workspace { agent_count: 2, .. }));
    assert!(matches!(&view.rows[4], TreeRow::Workspace { agent_count: 1, .. }));
}

#[test]
fn waiting_parent_uses_nerd_sleep_glyph_and_waits_for_active_descendants() {
    use ordust::gui::model::{tree_waiting_text, waiting_descendants, WAITING_GLYPH};
    let state_dir = sandbox("gui-waiting");
    let mut state = fixture();
    let mut view = GuiState::with_model(state.clone(), &state_dir, "fake-model", CAP);
    assert_eq!(waiting_descendants(&state, &state.agents[0]), 1);
    assert_eq!(format_tree_row(&view.rows[1], 0), format!("{} root-name", WAITING_GLYPH));
    assert_eq!(tree_waiting_text(&view.rows[1]), Some("waiting on 1 child"));
    assert_eq!(format_tree_row(&view.rows[2], 0), "● kid-name");

    state.agents[1].status = "done".into();
    view.refresh_state(state.clone());
    assert_eq!(waiting_descendants(&state, &state.agents[0]), 0);
    assert_eq!(format_tree_row(&view.rows[1], 0), "✓ root-name");
    assert_eq!(tree_waiting_text(&view.rows[1]), Some("1 child"));

    state.agents[0].status = "error".into();
    state.agents[1].status = "working".into();
    view.refresh_state(state.clone());
    assert_eq!(format_tree_row(&view.rows[1], 0), "✗ root-name  error");

    state.agents[0].status = "blocked".into();
    view.refresh_state(state);
    assert_eq!(format_tree_row(&view.rows[1], 0), "? root-name  needs you");
}

#[test]
fn blocked_agent_shows_needs_you_badge_status_hint_and_reply_action() {
    let state_dir = sandbox("gui-blocked");
    let mut state = fixture();
    state.agents[2].status = "blocked".into();
    state.agents[2].pending_question = Some("Which branch should I merge?\n(yes/no)".into());
    let mut view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    assert_eq!(status_glyph("blocked"), "?");
    assert_eq!(needs_attention("blocked"), Some("needs you"));
    assert_eq!(needs_attention("error"), Some("error"));
    let row = format_tree_row(&view.rows[5], 0);
    assert!(row.contains("?") && row.contains("needs you"), "{}", row);
    view.select_agent("b1");
    let status = status_bar_text(&view);
    assert!(status.contains("blocked"), "{}", status);
    assert!(status.contains("Which branch should I merge?"), "{}", status);
    assert!(!status.contains('\n'));

    assert_eq!(view.click_target(ClickTarget::Input), ordust::gui::model::Action::Redraw);
    for c in "main".chars() {
        view.handle_key(KeyInput { key: c.to_string(), control: false, alt: false, shift: false });
    }
    assert_eq!(view.handle_key(key("enter")), ordust::gui::model::Action::Reply {
        agent_id: "b1".into(),
        text: "main".into(),
    });
    assert_eq!(view.input, "");
}

