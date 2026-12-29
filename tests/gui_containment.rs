use ordust::gui::model::{
    compact_path, is_markdown_line, matching_lines, messages_to_lines, shorten,
    soft_break_long_tokens, status_bar_text, GuiState, TranscriptKind,
};
use ordust::{Agent, Message, State, Workspace};
use std::path::PathBuf;

const ZWSP: char = '\u{200b}';

fn state_with_long_fields() -> State {
    State {
        ui: Default::default(),
        agents: vec![Agent {
            id: "a1".into(),
            name: "root".into(),
            parent_id: None,
            workspace: "w1".into(),
            cwd: format!("/work/{}/deep/path", "x".repeat(200)),
            status: "blocked".into(),
            session_file: String::new(),
            created: 1,
            prompt_tokens: 123,
            completion_tokens: 456,
            pending_question: Some("q".repeat(300)), pending_options: Vec::new(),
            pending_approval: None,
            token_ratio: 1.0,
            model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
        }],
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "w".into(),
            path: "/work".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
    }
}

#[test]
fn soft_break_wraps_long_unbroken_token_without_mutating_text() {
    let raw = "a".repeat(500);
    let broken = soft_break_long_tokens(&raw, 24);
    assert!(broken.contains(ZWSP));
    assert_eq!(broken.replace(ZWSP, ""), raw);
    assert!(broken.split(ZWSP).all(|seg| seg.chars().count() <= 24));
}

#[test]
fn soft_break_preserves_words_and_short_text() {
    assert_eq!(soft_break_long_tokens("hello world", 24), "hello world");
    assert_eq!(soft_break_long_tokens("abc def", 0), "abc def");
    let mixed = format!("prefix {} suffix", "z".repeat(60));
    let broken = soft_break_long_tokens(&mixed, 20);
    assert_eq!(broken.replace(ZWSP, ""), mixed);
    assert!(broken.starts_with("prefix "));
    assert!(broken.ends_with(" suffix"));
}

#[test]
fn markdown_only_for_assistant_lines() {
    assert!(is_markdown_line(TranscriptKind::Assistant));
    for kind in [
        TranscriptKind::User,
        TranscriptKind::ToolCall,
        TranscriptKind::ToolResult,
        TranscriptKind::Notice,
        TranscriptKind::Error,
    ] {
        assert!(!is_markdown_line(kind));
    }
    let lines = messages_to_lines(&[
        Message { role: "user".into(), content: Some("**hi**".into()), name: None, tool_calls: None, tool_call_id: None, reasoning: None, images: None },
        Message { role: "assistant".into(), content: Some("# Title\n\n**bold** `code`".into()), name: None, tool_calls: None, tool_call_id: None, reasoning: None, images: None },
    ]);
    assert_eq!(lines.len(), 2);
    assert!(!is_markdown_line(lines[0].kind));
    assert!(is_markdown_line(lines[1].kind));
    assert_eq!(lines[1].text, "# Title\n\n**bold** `code`");
    assert_eq!(matching_lines(&lines, "**bold**"), vec![1]);
}

#[test]
fn containment_helpers_bound_width() {
    let compact = compact_path(&"x".repeat(100), 40);
    assert!(compact.chars().count() <= 40 && compact.ends_with('…'));
    assert_eq!(shorten(&"y".repeat(100), 60).chars().count(), 61);
    let dir = PathBuf::from("/tmp/ordust-scratch");
    let _ = std::fs::create_dir_all(&dir);
    let view = GuiState::with_model(state_with_long_fields(), &dir, &"m".repeat(120), 1000);
    let bar = status_bar_text(&view);
    assert!(bar.len() <= 320, "status bar too long: {}", bar.len());
    assert!(bar.contains("needs you:"));
    assert!(bar.contains("$—"));
}
