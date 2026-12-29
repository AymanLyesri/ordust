use crate::common;
use common::*;
use ordust::gui::model::{
    hit_test, hit_test_slash, inspect_at, inspect_screen, line_at_y, status_bar_hint, status_bar_parts,
    status_bar_text,
    transcript_line_bounds, Action, ClickTarget, ContextItem, GuiState, InspectRequest,
    LayoutGeometry, TranscriptKind, TranscriptLine,
    ARROW_WIDTH, CARD_MARGIN, FOOTER_BUTTON_WIDTH, FOOTER_INSPECT_LEFT,
    FOOTER_INSPECT_WIDTH, FOOTER_LARGER_LEFT, FOOTER_SMALLER_LEFT, FOOTER_THEME_LEFT, HEADER_HEIGHT,
    INSPECT_HINT, ROW_HEIGHT, STATUS_HEIGHT, WORKSPACE_ADD_RIGHT, WORKSPACE_ADD_WIDTH,
};
use serde_json::Value;

fn geom(view: &GuiState) -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width: view.sidebar_width,
        header_height: HEADER_HEIGHT,
        row_height: ROW_HEIGHT,
        arrow_width: ARROW_WIDTH,
        row_count: view.rows.len(),
        input_top: 720.0 - STATUS_HEIGHT - view.input_row_height(),
        footer_top: 720.0 - STATUS_HEIGHT,
    }
}

fn view(name: &str) -> GuiState {
    let sb = sandbox(name);
    GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000)
}

fn inspect(v: &GuiState, x: f32, y: f32) -> ordust::gui::model::InspectInfo {
    let g = geom(v);
    inspect_at(&InspectRequest {
        view: v,
        geometry: &g,
        x,
        y,
        width: 1280.0,
        height: 720.0,
        transcript_top: CARD_MARGIN + 1.0,
        transcript_scroll: 0.0,
    })
}

fn assert_schema(info: &ordust::gui::model::InspectInfo, expected_id: &str) {
    let v = &info.value;
    for key in ["screen", "component", "source_hint", "id", "kind", "label", "text", "bounds", "action", "state"] {
        assert!(v.get(key).is_some(), "missing {} in {}", key, info.json);
    }
    assert_eq!(v["id"], expected_id);
    assert_eq!(info.status, format!("inspect copied: {}", expected_id));
    for key in ["x", "y", "w", "h"] {
        assert!(v["bounds"].get(key).is_some_and(|n| n.is_number()), "bad bounds in {}", info.json);
    }
    assert!(v["source_hint"].as_str().unwrap().starts_with("src/gui/"));
    assert!(info.json.contains("\n"), "pretty JSON expected");
}

#[test]
fn inspect_json_describes_footer_buttons_and_layout() {
    let v = view("evolve-inspect-footer");
    let g = geom(&v);
    let fy = g.footer_top + 10.0;
    assert_eq!(hit_test(FOOTER_INSPECT_LEFT + 10.0, fy, &g, &v.rows), ClickTarget::InspectButton);
    assert_eq!(hit_test(FOOTER_THEME_LEFT + 10.0, fy, &g, &v.rows), ClickTarget::ThemeButton);
    assert_eq!(hit_test(FOOTER_SMALLER_LEFT + 10.0, fy, &g, &v.rows), ClickTarget::FontSmallerButton);
    assert_eq!(hit_test(FOOTER_LARGER_LEFT + 10.0, fy, &g, &v.rows), ClickTarget::FontLargerButton);
    assert!(FOOTER_INSPECT_LEFT + FOOTER_INSPECT_WIDTH < 300.0, "all footer buttons must fit 300px sidebar");
    assert_eq!(hit_test(FOOTER_LARGER_LEFT + FOOTER_BUTTON_WIDTH - 2.0, fy, &g, &v.rows), ClickTarget::FontLargerButton);
    assert_eq!(hit_test(FOOTER_INSPECT_LEFT - 2.0, fy, &g, &v.rows), ClickTarget::None);
    assert_eq!(hit_test(FOOTER_INSPECT_LEFT + FOOTER_INSPECT_WIDTH + 6.0, fy, &g, &v.rows), ClickTarget::None);

    let info = inspect(&v, FOOTER_INSPECT_LEFT + 10.0, fy);
    assert_schema(&info, "inspect-toggle");
    assert_eq!(info.value["screen"], "main");
    assert_eq!(info.value["kind"], "button");
    assert_eq!(info.value["action"], "toggle-inspect");
    assert_eq!(info.value["state"]["active"], false);
    assert_eq!(info.value["source_hint"], "src/gui/view/render/sidebar.rs");
    assert_eq!(info.value["bounds"]["x"], FOOTER_INSPECT_LEFT as i32);
    assert_eq!(info.value["bounds"]["w"], FOOTER_INSPECT_WIDTH as i32);

    let theme = inspect(&v, FOOTER_THEME_LEFT + 5.0, fy);
    assert_schema(&theme, "theme-toggle");
    assert_eq!(theme.value["action"], "set-theme");
    let smaller = inspect(&v, FOOTER_SMALLER_LEFT + 5.0, fy);
    assert_schema(&smaller, "font-smaller");
    let larger = inspect(&v, FOOTER_LARGER_LEFT + 5.0, fy);
    assert_schema(&larger, "font-larger");
    assert_eq!(larger.value["bounds"]["w"], FOOTER_BUTTON_WIDTH as i32);
    let footer = inspect(&v, 200.0, fy);
    assert_schema(&footer, "sidebar-footer");
    assert_eq!(footer.value["state"]["inspect_mode"], false);
}

#[test]
fn inspect_toggle_sets_hint_and_click_target_maps_to_action() {
    let mut v = view("evolve-inspect-toggle");
    assert!(!v.inspect_mode);
    assert_eq!(v.click_target(ClickTarget::InspectButton), Action::ToggleInspect);
    assert!(v.toggle_inspect());
    assert!(v.inspect_mode);
    assert!(v.status_line.is_empty(), "hint must not be duplicated in status_line");
    assert_eq!(status_bar_hint(&v), INSPECT_HINT);
    assert_eq!(status_bar_text(&v).matches("inspect:").count(), 1);
    assert!(status_bar_text(&v).contains("  |  "));
    let g = geom(&v);
    let info = inspect(&v, FOOTER_INSPECT_LEFT + 10.0, g.footer_top + 10.0);
    assert_eq!(info.value["state"]["active"], true);
    v.status_line = "inspect copied: status-bar-right".into();
    assert!(status_bar_hint(&v).contains(INSPECT_HINT));
    assert!(status_bar_hint(&v).contains("inspect copied:"));
    assert!(!v.toggle_inspect());
    assert!(!v.inspect_mode);
    assert!(v.status_line.is_empty());
    assert!(status_bar_hint(&v).is_empty());
}

#[test]
fn inspect_transcript_uses_variable_row_bounds_for_wrapped_lines() {
    let mut v = view("evolve-inspect-bounds");
    let long = "x".repeat(260);
    v.transcripts.insert("a1".into(), vec![
        TranscriptLine { kind: TranscriptKind::Assistant, text: long.clone() },
        TranscriptLine { kind: TranscriptKind::User, text: "short reply".into() },
    ]);
    let bounds = transcript_line_bounds(&v.transcripts["a1"], 900.0, 11.0, 20.0, |_| false);
    assert!(bounds[0].1 - bounds[0].0 > 40.0, "wrapped line should be taller: {:?}", bounds[0]);
    assert_eq!(line_at_y(&bounds, bounds[0].1 - 1.0), Some(0));
    assert_eq!(line_at_y(&bounds, bounds[1].0 + 1.0), Some(1));
    let first = inspect(&v, 700.0, bounds[0].1 - 1.0);
    assert_schema(&first, "transcript-line-0");
    assert_eq!(first.value["state"]["text_len"], 260);
    assert_eq!(first.value["bounds"]["h"], (bounds[0].1 - bounds[0].0).round() as i32);
    assert!(first.value["text"].as_str().unwrap().chars().count() >= 160);
    let second = inspect(&v, 700.0, bounds[1].0 + 1.0);
    assert_schema(&second, "transcript-line-1");
    assert_eq!(second.value["state"]["kind"], "User");
    assert_eq!(second.value["text"], "short reply");
}

#[test]
fn inspect_covers_sidebar_rows_input_status_transcript_and_fallback() {
    let sb = sandbox("evolve-inspect-elements");
    let mut v = GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000);
    let g = geom(&v);
    let empty = inspect(&v, 600.0, 200.0);
    assert_schema(&empty, "empty-state-panel");
    assert_eq!(empty.value["state"]["profile"], "angel");
    assert_eq!(empty.value["state"]["agent"], "a1");
    assert_eq!(empty.value["state"]["agent_name"], "root");
    assert_eq!(empty.value["state"]["workspace"], "w1");
    assert!(empty.value["state"]["cwd"].as_str().unwrap().contains("ordust-scratch"));
    assert!(empty.value["state"]["skills"].as_array().unwrap().iter().any(|s| s == "ordo-orchestration"));
    assert_eq!(empty.value["state"]["rows"].as_array().unwrap().len(), 7);

    let ws = inspect(&v, 100.0, HEADER_HEIGHT + 10.0);
    assert_schema(&ws, "workspace-w1");
    assert_eq!(ws.value["kind"], "workspace-row");
    assert_eq!(ws.value["state"]["agent_count"], 1);
    assert!(ws.value["state"]["path"].as_str().unwrap().contains("ordust-scratch"));
    let collapse = inspect(&v, 10.0, HEADER_HEIGHT + 10.0);
    assert_schema(&collapse, "workspace-collapse-w1");
    assert_eq!(collapse.value["action"], "toggle-collapse");
    let add_x = g.sidebar_width - WORKSPACE_ADD_RIGHT - WORKSPACE_ADD_WIDTH / 2.0;
    assert_eq!(hit_test(add_x, HEADER_HEIGHT + 10.0, &g, &v.rows), ClickTarget::WorkspaceAddAgentButton(0));
    let add = inspect(&v, add_x, HEADER_HEIGHT + 10.0);
    assert_schema(&add, "workspace-add-agent-w1");
    assert_eq!(add.value["kind"], "workspace-row");
    assert_eq!(add.value["label"], "Add agent");
    assert_eq!(add.value["action"], "add-agent");
    assert_eq!(add.value["state"]["agent_count"], 1);
    assert_eq!(add.value["state"]["collapsed"], false);
    let agent = inspect(&v, 100.0, HEADER_HEIGHT + ROW_HEIGHT + 10.0);
    assert_schema(&agent, "agent-a1");
    assert_eq!(agent.value["state"]["status"], "idle");
    assert_eq!(agent.value["state"]["parent_id"], Value::Null);
    assert!(agent.value["state"]["session_file"].is_string());
    assert!(agent.value["state"]["model"].is_string());
    let menu_x = g.sidebar_width - 12.0;
    assert_eq!(hit_test(menu_x, HEADER_HEIGHT + ROW_HEIGHT + 10.0, &g, &v.rows), ClickTarget::AgentMenu(1));
    let menu = inspect(&v, menu_x, HEADER_HEIGHT + ROW_HEIGHT + 10.0);
    assert_schema(&menu, "agent-menu-a1");
    assert_eq!(menu.value["kind"], "button");
    assert_eq!(menu.value["action"], "open-agent-menu");
    assert_eq!(menu.value["bounds"]["w"], 24);
    let plus = inspect(&v, g.sidebar_width - 10.0, 20.0);
    assert_schema(&plus, "new-workspace");
    assert_eq!(plus.value["action"], "pick-folder");

    let input = inspect(&v, 700.0, g.input_top + 20.0);
    assert_schema(&input, "prompt-input");
    assert_eq!(input.value["kind"], "input");
    assert_eq!(input.value["action"], "input");
    assert_eq!(input.value["state"]["input_len"], 0);
    assert_eq!(input.value["state"]["pending_question"], Value::Null);
    let left = inspect(&v, 500.0, g.footer_top + 10.0);
    assert_schema(&left, "status-bar-left-openai");
    assert_eq!(left.value["state"]["context_cap"], 60_000);
    assert_eq!(left.value["state"]["ctx_percent"], 0.0);
    assert!(left.value["state"]["cwd"].is_string());
    assert_eq!(left.value["state"]["queued"], 0);
    let right = inspect(&v, 1200.0, g.footer_top + 10.0);
    assert_schema(&right, "status-bar-right");
    assert_eq!(right.value["state"]["inspect_mode"], false);
    let (_, _, right_text, _) = status_bar_parts(&v);
    assert!(right_text.contains(" | "), "{}", right_text);
    assert!(!right_text.contains(','), "{}", right_text);

    v.transcripts.insert("a1".into(), vec![
        TranscriptLine { kind: TranscriptKind::User, text: "hello inspect".into() },
        TranscriptLine { kind: TranscriptKind::Assistant, text: "ready".into() },
    ]);
    let line = inspect(&v, 700.0, 50.0);
    assert_schema(&line, "transcript-line-1");
    assert_eq!(line.value["state"]["kind"], "Assistant");
    assert_eq!(line.value["text"], "ready");
    assert_eq!(line.value["state"]["text_len"], 5);
    assert_eq!(line.value["state"]["agent_name"], "root");
    assert_eq!(line.value["state"]["profile"], "angel");
    assert_eq!(line.value["state"]["cwd"], v.state.agents[0].cwd);

    v.state.agents[0].pending_approval = Some(ordust::PendingApproval {
        tool: "bash".into(), summary: "rm -rf /tmp/x".into(),
    });
    v.refresh_state(v.state.clone());
    let card = inspect(&v, 700.0, 40.0);
    assert_schema(&card, "approval-card");
    assert_eq!(card.value["state"]["destructive"], true);
    v.state.agents[0].pending_approval = None;
    v.state.agents[0].pending_question = Some("which port?".into());
    v.state.agents[0].pending_options = vec!["8080".into(), "9090".into()];
    v.refresh_state(v.state.clone());
    let answer = inspect(&v, 700.0, 40.0);
    assert_schema(&answer, "question-widget");
    assert_eq!(answer.value["text"], "which port?");
    assert_eq!(answer.value["state"]["options"], json!(["8080", "9090"]));
    assert!(v.transcript_lines().len() == 2, "inspection must not mutate transcript");
}

#[test]
fn inspect_empty_state_includes_selected_agent_configuration() {
    let mut v = view("evolve-inspect-empty-agent");
    assert!(v.select_agent("a1"));
    let info = inspect(&v, 600.0, 200.0);
    assert_schema(&info, "empty-state-panel");
    let state = &info.value["state"];
    assert_eq!(state["agent"], "a1");
    assert_eq!(state["agent_name"], "root");
    assert_eq!(state["workspace"], "w1");
    assert!(state["cwd"].as_str().unwrap().contains("ordust-scratch"));
    assert_eq!(state["profile"], "angel");
    assert_eq!(state["model"], "deepseek-v4.1-flash");
    assert_eq!(state["provider"], "openai");
    assert_eq!(state["permission_mode"], "yolo");
    assert_eq!(state["context_cap"], 60_000);
    assert!(state["skills"].as_array().unwrap().iter().any(|s| s == "ordo-orchestration"));
    let keys: Vec<&str> = state["rows"].as_array().unwrap().iter()
        .map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["Profile", "Skills", "Model", "Provider", "Context", "Workspace", "Permission"]);
}

#[test]
fn inspect_reports_overlay_screen_and_items() {
    let mut v = view("evolve-inspect-overlays");
    let g = geom(&v);
    assert_eq!(inspect_screen(&v), "main");

    v.open_palette();
    assert_eq!(inspect_screen(&v), "command-palette");
    let palette = inspect(&v, 640.0, 360.0);
    assert!(palette.value["id"].as_str().unwrap().starts_with("palette-row-"));
    assert_eq!(palette.value["screen"], "command-palette");
    assert_eq!(palette.value["action"], "palette-execute");

    v.close_palette();
    v.open_help();
    assert_eq!(inspect_screen(&v), "help");
    let help = inspect(&v, 640.0, 360.0);
    assert!(help.value["id"].as_str().unwrap().starts_with("help-row-"));
    assert_eq!(help.value["screen"], "help");
    v.close_help();

    v.open_search();
    assert_eq!(inspect_screen(&v), "search");
    let search = inspect(&v, 700.0, g.input_top - 10.0);
    assert_schema(&search, "search-bar");
    v.close_search();

    assert!(v.open_history(vec![ordust::SessionInfo {
        file: "/tmp/ordust-scratch/a1.jsonl".into(), name: "a1".into(),
        messages: 2, preview: "hello".into(),
    }]));
    assert_eq!(inspect_screen(&v), "history");
    let history = inspect(&v, 700.0, 100.0);
    assert_eq!(history.value["screen"], "history");
    assert!(history.value["id"].as_str().unwrap().starts_with("history-"));
    v.close_history();

    v.model_picker_open = true;
    assert_eq!(inspect_screen(&v), "model-picker");
    let picker = inspect(&v, 700.0, 100.0);
    assert_eq!(picker.value["screen"], "model-picker");
    v.model_picker_open = false;

    v.focus = ordust::gui::model::Focus::Input;
    v.set_input("/mo".into());
    assert!(v.slash_popover_visible());
    assert_eq!(inspect_screen(&v), "slash");
    let count = v.slash_items().len();
    assert_eq!(hit_test_slash(600.0, g.input_top - 20.0, &g, &v.rows, count), ClickTarget::SlashItem(0));
    let slash = inspect(&v, 600.0, g.input_top - 20.0);
    assert_eq!(slash.value["screen"], "slash");
    assert_eq!(slash.value["id"], "slash-item-/model");

    v.set_input("@r".into());
    v.refresh_mention();
    assert!(v.mention_popover_visible());
    assert_eq!(inspect_screen(&v), "mention");
    let mention = inspect(&v, 600.0, g.input_top - 20.0);
    assert_eq!(mention.value["screen"], "mention");
    assert!(mention.value["id"].as_str().unwrap().starts_with("mention-item-"));

    v.context_menu.open(400.0, 120.0, vec![ContextItem {
        label: "Copy".into(), enabled: true, destructive: false,
        action: Action::CopyText("x".into()),
    }], "Enter choose");
    assert_eq!(inspect_screen(&v), "context-menu");
    let menu = inspect(&v, 450.0, 145.0);
    assert_schema(&menu, "context-menu-item-0");
    assert_eq!(menu.value["screen"], "context-menu");
    assert_eq!(menu.value["action"], "none");
}

#[test]
fn inspect_follows_profile_model_and_override() {
    let mut v = view("evolve-inspect-model");
    assert!(v.select_agent("a1"));
    let sidebar_model = |v: &GuiState| inspect(v, 120.0, 90.0).value["state"]["model"].clone();
    assert_eq!(sidebar_model(&v), "deepseek-v4.1-flash");
    v.state.agents[0].profile = "worker".into();
    v.rebuild_rows();
    assert_eq!(sidebar_model(&v), "hy4-flash");
    v.state.agents[0].model = Some("pinned-model".into());
    v.rebuild_rows();
    assert_eq!(sidebar_model(&v), "pinned-model");
    assert_eq!(inspect(&v, 600.0, 200.0).value["state"]["model"], "pinned-model");
    v.state.agents[0].model = None;
    v.rebuild_rows();
    assert_eq!(inspect(&v, 600.0, 200.0).value["state"]["model"], "hy4-flash");
}
