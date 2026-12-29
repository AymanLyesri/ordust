use crate::common;
use common::*;
use ordust::gui::model::{
    status_bar_parts, status_bar_text, tool_preview, Action, GuiState, TranscriptKind, TranscriptLine,
};

#[test]
fn window_selection_text_strips_rendering_soft_breaks() {
    let raw = "highlight this word";
    let rendered = raw.replacen(' ', "\u{200b} ", 2);
    assert_eq!(ordust::gui::clean_selected_text(&rendered), raw);
    assert_eq!(ordust::gui::clean_selected_text("plain text"), "plain text");
}

fn view(name: &str) -> GuiState {
    let sb = sandbox(name);
    GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", 60_000)
}

#[test]
fn clicking_long_tool_row_toggles_expand_without_copying() {
    let mut v = view("evolve-click-toggle");
    let raw = (1..=10).map(|i| format!("line {}", i)).collect::<Vec<_>>().join("\n");
    v.transcripts.insert("a1".into(), vec![
        TranscriptLine { kind: TranscriptKind::User, text: "look".into() },
        TranscriptLine { kind: TranscriptKind::ToolResult, text: raw.clone() },
    ]);
    assert!(v.line_needs_toggle(1));
    assert!(!v.line_needs_toggle(0));
    assert!(!v.is_tool_expanded(1));
    let (collapsed, truncated) = tool_preview(&raw, false);
    assert!(truncated && !collapsed.contains("line 10"));

    assert!(v.toggle_line_expand(1));
    assert!(v.is_tool_expanded(1));
    let (expanded, truncated) = tool_preview(&raw, true);
    assert!(!truncated && expanded == raw);
    assert!(v.status_line.is_empty(), "click expand must not set copied status");
    assert!(v.selection.is_none());

    assert!(v.toggle_line_expand(1));
    assert!(!v.is_tool_expanded(1));
    assert!(!v.toggle_line_expand(0), "short non-tool line is not togglable");
    assert!(v.expanded_lines.is_empty());
}

#[test]
fn drag_selection_copies_exact_raw_text_and_shows_copied_in_status_bar() {
    let mut v = view("evolve-drag-copy");
    let raw_user = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(3);
    let raw_tool = "line one\nline two\nline three\nline four\nline five";
    v.transcripts.insert("a1".into(), vec![
        TranscriptLine { kind: TranscriptKind::User, text: raw_user.clone() },
        TranscriptLine { kind: TranscriptKind::Assistant, text: "answer".into() },
        TranscriptLine { kind: TranscriptKind::ToolResult, text: raw_tool.to_string() },
    ]);
    v.start_selection(0);
    v.extend_selection(2);
    assert_eq!(v.selection_range(), Some((0, 2)));
    let copied = v.copy_drag_selection();
    assert_eq!(copied, format!("{}\nanswer\n{}", raw_user, raw_tool));
    assert!(!copied.contains('\u{200b}'));
    assert_eq!(v.selection_range(), None);
    assert_eq!(v.status_line, "copied");
    assert!(status_bar_text(&v).contains("copied"));

    v.start_selection(2);
    v.extend_selection(0);
    assert_eq!(v.copy_drag_selection(), copied, "reverse drag copies the same range");
    assert_eq!(v.status_line, "copied");
    assert!(status_bar_text(&v).contains("copied"));
}

#[test]
fn right_click_copy_menu_keeps_exact_raw_line() {
    let mut v = view("evolve-right-click-copy");
    let raw = "start ".repeat(60);
    v.transcripts.insert("a1".into(), vec![
        TranscriptLine { kind: TranscriptKind::Assistant, text: "short".into() },
        TranscriptLine { kind: TranscriptKind::ToolResult, text: raw.clone() },
    ]);
    assert!(v.open_transcript_context_menu(1, 400.0, 120.0));
    assert_eq!(v.context_menu.items[0].label, "Copy");
    assert_eq!(v.context_menu.items[0].action, Action::CopyText(raw));
    assert_eq!(v.handle_key(ordust::gui::model::KeyInput {
        key: "enter".into(), control: false, alt: false, shift: false,
    }), Action::CopyText(v.transcript_lines()[1].text.clone()));
}

#[test]
fn status_bar_divides_left_and_right_cell_groups() {
    let mut v = view("evolve-status-split");
    v.provider = "opencode".into();
    v.status_line = "copied".into();
    let (left, bar, right, _) = status_bar_parts(&v);
    assert!(left.contains("opencode/deepseek-v4.1-flash"));
    assert!(left.contains("yolo"));
    assert!(left.contains("idle"));
    assert!(left.contains("ctx "));
    assert!(bar.starts_with('[') && bar.chars().count() == 12);
    assert!(right.contains("tok/s"));
    assert!(right.contains("cache"));
    assert!(right.contains("↑") && right.contains("↓"));
    assert!(right.contains("$"));
    assert!(right.contains("queued"));
    assert!(!left.contains("tok/s"), "right-side cells must not be in left group");
    assert!(!right.contains("opencode/deepseek-v4.1-flash"), "left-side cells must not be in right group");
    assert!(status_bar_text(&v).contains("copied"));
}
