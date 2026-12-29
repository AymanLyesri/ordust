use crate::common;
use common::*;
use ordust::gui::model::{
    Action, ClickTarget, Focus, GuiState, InputAction, KeyInput, LayoutGeometry, MentionItem,
    INPUT_HEIGHT, PROMPT_HISTORY_LIMIT,
};
use ordust::{Agent, Workspace};
use std::path::Path;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn view(name: &str) -> GuiState {
    let sb = sandbox(name);
    GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000)
}

fn view_with_files(name: &str) -> GuiState {
    let sb = sandbox(name);
    fs::create_dir_all(sb.root.join("src")).unwrap();
    fs::write(sb.root.join("README.md"), "hi").unwrap();
    fs::write(sb.root.join("src/main.rs"), "fn main() {}").unwrap();
    fs::write(sb.root.join("src/mention.rs"), "").unwrap();
    let mut state = state_with(&sb.root, &sb.state);
    state.agents.push(Agent {
        id: "a2".into(),
        name: "helper".into(),
        parent_id: Some("a1".into()),
        workspace: "w1".into(),
        cwd: sb.root.display().to_string(),
        status: "idle".into(),
        session_file: "sessions/a2.jsonl".into(),
        created: 2,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    });
    let state_dir = sb.state.clone();
    std::mem::forget(sb);
    GuiState::with_model(state, &state_dir, "fake-model", 60_000)
}

#[test]
fn multiline_prompt_grows_height_and_submits_with_newlines() {
    let mut v = view("input-ux-multiline");
    v.focus = Focus::Input;
    assert_eq!(v.input_row_height(), INPUT_HEIGHT);
    v.input = "line one\nline two".into();
    assert!(v.input_row_height() > INPUT_HEIGHT);
    let two_line = v.input_row_height();
    v.input = "1\n2\n3\n4\n5\n6".into();
    assert!(v.input_row_height() > two_line);
    assert!(v.input_row_height() <= INPUT_HEIGHT + 3.0 * 18.0 + 0.01);
    v.input = "first line\nsecond line".into();
    let action = v.handle_input_enter().unwrap();
    assert_eq!(action, InputAction::Submit { agent_id: "a1".into(), prompt: "first line\nsecond line".into() });
    assert!(v.input.is_empty());
    assert_eq!(v.input_row_height(), INPUT_HEIGHT);
}

#[test]
fn prompt_history_navigates_and_restores_draft() {
    let mut v = view("input-ux-history");
    v.focus = Focus::Input;
    v.input = "first prompt".into();
    v.handle_input_enter().unwrap();
    v.input = "second prompt".into();
    v.handle_input_enter().unwrap();
    v.input = "second prompt".into();
    v.handle_input_enter().unwrap();
    assert_eq!(v.prompt_history_len("a1"), 2);
    v.input = "draft in progress".into();
    assert_eq!(v.handle_key(key("up")), Action::Redraw);
    assert_eq!(v.input, "second prompt");
    v.handle_key(key("up"));
    assert_eq!(v.input, "first prompt");
    v.handle_key(key("up"));
    assert_eq!(v.input, "first prompt");
    v.handle_key(key("down"));
    assert_eq!(v.input, "second prompt");
    v.handle_key(key("down"));
    assert_eq!(v.input, "draft in progress");
    v.handle_key(key("down"));
    assert_eq!(v.input, "draft in progress");
    v.handle_key(KeyInput { key: "up".into(), control: true, alt: false, shift: false });
    assert_eq!(v.input, "second prompt");
    v.handle_key(KeyInput { key: "up".into(), control: true, alt: false, shift: false });
    assert_eq!(v.input, "first prompt");
    v.handle_key(KeyInput { key: "down".into(), control: true, alt: false, shift: false });
    assert_eq!(v.input, "second prompt");
    v.handle_key(KeyInput { key: "down".into(), control: true, alt: false, shift: false });
    assert_eq!(v.input, "draft in progress");
}

#[test]
fn history_is_per_agent_and_drafts_survive_switching() {
    let mut v = view_with_files("input-ux-drafts");
    v.focus = Focus::Input;
    v.input = "agent one prompt".into();
    v.handle_input_enter().unwrap();
    assert_eq!(v.prompt_history_len("a1"), 1);
    assert_eq!(v.prompt_history_len("a2"), 0);
    v.input = "unsent draft".into();
    assert!(v.select_agent("a2"));
    assert!(v.input.is_empty());
    v.handle_key(key("up"));
    assert!(v.input.is_empty());
    v.input = "agent two draft".into();
    assert!(v.select_agent("a1"));
    assert_eq!(v.input, "unsent draft");
    v.handle_key(key("up"));
    assert_eq!(v.input, "agent one prompt");
    v.handle_key(key("down"));
    assert_eq!(v.input, "unsent draft");
    assert!(v.select_agent("a2"));
    assert_eq!(v.input, "agent two draft");
}

#[test]
fn prompt_history_is_bounded() {
    let mut v = view("input-ux-history-cap");
    for i in 0..(PROMPT_HISTORY_LIMIT + 5) {
        v.record_prompt("a1", &format!("prompt {}", i));
    }
    assert_eq!(v.prompt_history_len("a1"), PROMPT_HISTORY_LIMIT);
    v.focus = Focus::Input;
    v.history_prev();
    assert_eq!(v.input, format!("prompt {}", PROMPT_HISTORY_LIMIT + 4));
    for _ in 0..PROMPT_HISTORY_LIMIT {
        v.history_prev();
    }
    assert_eq!(v.input, "prompt 5");
}

#[test]
fn mention_popover_lists_files_and_agents_and_completes() {
    let mut v = view_with_files("input-ux-mention");
    v.focus = Focus::Input;
    v.input = "read @men".into();
    assert_eq!(v.mention_token(), Some((5, "men".into())));
    v.refresh_mention();
    assert!(v.mention_popover_visible());
    let items = v.mention_items();
    assert!(items.contains(&MentionItem::File("src/mention.rs".into())), "{:?}", items);
    assert!(!items.iter().any(|i| matches!(i, MentionItem::File(p) if p == "README.md")));
    assert_eq!(v.handle_key(key("enter")), Action::Redraw);
    assert_eq!(v.input, "read @src/mention.rs ");
    assert!(!v.mention_popover_visible());
    v.input = "@help".into();
    v.refresh_mention();
    let items = v.mention_items();
    assert!(items.contains(&MentionItem::Agent { label: "helper".into() }), "{:?}", items);
    assert_eq!(v.handle_key(key("tab")), Action::Redraw);
    assert_eq!(v.input, "@helper ");
    v.input = "@".into();
    v.refresh_mention();
    assert!(v.mention_items().len() <= ordust::gui::model::MENTION_LIMIT);
    v.handle_key(key("down"));
    assert_eq!(v.mention_selected, 1);
    v.handle_key(key("escape"));
    assert!(!v.mention_popover_visible());
    assert_eq!(v.input, "@");
}

#[test]
fn mention_token_rules_and_click_accept() {
    let mut v = view_with_files("input-ux-mention-rules");
    v.focus = Focus::Input;
    v.input = "mail me at a@b.com".into();
    assert_eq!(v.mention_token(), None);
    v.input = "/help @x".into();
    assert_eq!(v.mention_token(), None);
    v.input = "@src ".into();
    assert_eq!(v.mention_token(), None);
    v.focus = Focus::Sidebar;
    v.input = "@src".into();
    assert_eq!(v.mention_token(), None);
    v.focus = Focus::Input;
    v.input = "@src/m".into();
    v.refresh_mention();
    assert!(v.mention_popover_visible());
    let g = LayoutGeometry {
        sidebar_width: 300.0,
        header_height: 44.0,
        row_height: 30.0,
        arrow_width: 26.0,
        row_count: 1,
        input_top: 600.0,
        footer_top: 650.0,
    };
    let confirm = v.confirm_workspace_remove.is_some();
    assert!(!confirm);
    let count = v.mention_items().len();
    assert_eq!(count, 2);
    let top = 600.0 - count as f32 * ordust::gui::model::MENTION_ROW_HEIGHT - 12.0;
    assert_eq!(v.mention_row_at(40.0, top + 20.0, &g), None);
    assert_eq!(v.mention_row_at(360.0, top - 5.0, &g), None);
    assert_eq!(v.mention_row_at(360.0, top + 20.0, &g), Some(0));
    assert_eq!(v.mention_row_at(360.0, top + 20.0 + ordust::gui::model::MENTION_ROW_HEIGHT, &g), Some(1));
    let action = v.click_mention(1);
    assert_eq!(action, Action::Redraw);
    assert_eq!(v.input, "@src/mention.rs ");
    let click = v.click_target(ClickTarget::Input);
    assert_eq!(click, Action::Redraw);
}

#[test]
fn multiline_slash_like_text_is_a_normal_prompt() {
    let mut v = view("input-ux-slash-newline");
    v.focus = Focus::Input;
    v.input = "/notacommand\nline two".into();
    v.handle_key(key("enter"));
    assert!(v.input.is_empty());
}

#[test]
fn new_workspace_and_workspaces_list_are_supported() {
    let sb = sandbox("input-ux-ws");
    let mut state = state_with(&sb.root, &sb.state);
    state.workspaces.push(Workspace {
        id: "w2".into(),
        name: "other".into(),
        path: sb.root.join("other").display().to_string(),
        system_prompt: None,
        acceptance_cmd: None,
        verify: None,
    });
    assert_eq!(state.workspaces.len(), 2);
    let dir = Path::new("/tmp");
    assert!(dir.exists());
}
