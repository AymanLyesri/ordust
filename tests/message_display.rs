use crate::common;

use common::sandbox;
use ordust::gui::model::{
    follow_list, is_right_aligned, item_at_y, line_bounds, message_prefix, new_list, reengage_follow,
    soft_break_long_tokens, status_bar_text, tool_call_display, tool_color, GuiState,
    Message, TranscriptKind, TranscriptLine, BASH_TOOL_BG, SOFT_BREAK_CAP,
};
use ordust::{EngineEvent, State, Workspace};

fn fixture_view() -> GuiState {
    let sb = sandbox("msgdisplay");
    let state = State {
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: sb.root.display().to_string(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
        agents: vec![ordust::Agent {
            id: "a1".into(),
            name: "root".into(),
            workspace: "w1".into(),
            parent_id: None,
            cwd: sb.root.display().to_string(),
            status: "idle".into(),
            model: None,
            created: 1,
            session_file: "sessions/a1.jsonl".into(),
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_tokens: 0,
            token_ratio: 1.0,
            last_tok_s: 0.0,
            reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
            pending_question: None, pending_options: Vec::new(),
            pending_approval: None,
        }],
        ui: Default::default(),
    };
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 400);
    view.select_agent("a1");
    view
}

#[test]
fn user_messages_are_right_aligned_without_you_marker() {
    assert!(is_right_aligned(TranscriptKind::User));
    for kind in [
        TranscriptKind::Assistant,
        TranscriptKind::ToolCall,
        TranscriptKind::ToolResult,
        TranscriptKind::Notice,
        TranscriptKind::Error,
    ] {
        assert!(!is_right_aligned(kind));
    }
    assert_eq!(message_prefix(TranscriptKind::User), "");
    assert_eq!(message_prefix(TranscriptKind::Assistant), "");
    assert_eq!(message_prefix(TranscriptKind::ToolCall), "");
    assert_eq!(message_prefix(TranscriptKind::ToolResult), "result ");
    assert_eq!(message_prefix(TranscriptKind::Notice), "notice ");
    assert_eq!(message_prefix(TranscriptKind::Error), "error ");

    let mut view = fixture_view();
    view.apply_event("a1", &EngineEvent::UserPrompt("hello from the user".into()));
    view.apply_event("a1", &EngineEvent::TextDelta("hello from the model".into()));
    let lines = view.transcript_lines();
    assert_eq!(lines[0].kind, TranscriptKind::User);
    assert_eq!(lines[0].text, "hello from the user");
    assert_eq!(lines[1].kind, TranscriptKind::Assistant);
    assert_eq!(lines[1].text, "hello from the model");
    assert!(!view.transcript_lines().iter().any(|l| l.text.starts_with("you")));
}

#[test]
fn tool_calls_show_bash_command_and_mapped_colors() {
    let args = r#"{"command": "echo \"STATE=${ORDUST_STATE_DIR:-unset}\"; ls -d /tmp"}"#;
    let display = tool_call_display("bash", args);
    assert_eq!(display, "bash echo \"STATE=${ORDUST_STATE_DIR:-unset}\"; ls -d /tmp");
    assert_eq!(tool_call_display("bash", "{broken json"), "bash {broken json");
    assert_eq!(tool_call_display("bash", r#"{"path":"a.txt"}"#), "bash {\"path\":\"a.txt\"}");
    assert_eq!(tool_call_display("read", r#"{"path":"a.txt"}"#), "read a.txt");
    assert_eq!(tool_call_display("read", "{broken json"), "read {broken json");
    assert_eq!(tool_call_display("read", r#"{}"#), "read {}");
    assert_eq!(tool_call_display("write", r#"{"path":"out.txt","content":"x"}"#), "write out.txt");
    assert_eq!(tool_call_display("edit", r#"{"path":"src/main.rs"}"#), "edit src/main.rs");
    assert_eq!(BASH_TOOL_BG, 0x1E1E1E);
    for (name, hex) in [
        ("bash", 0x7EA888u32),
        ("write", 0xA3B882),
        ("edit", 0xC2A66B),
        ("grep", 0xA18AB8),
        ("glob", 0x86AEB5),
        ("spawn_agent", 0x9990C2),
        ("ask_user", 0xC09A75),
        ("web-search", 0x9AA0A6),
        ("read", 0x7EA0C2),
    ] {
        assert_eq!(tool_color(name), Some(hex), "{}", name);
        let channels = [((hex >> 16) & 255) as f32, ((hex >> 8) & 255) as f32, (hex & 255) as f32];
        let spread = (channels.iter().copied().fold(0.0_f32, f32::max)
            - channels.iter().copied().fold(255.0_f32, f32::min)) / 255.0;
        assert!(spread < 0.45 && channels.iter().all(|c| *c >= 100.0), "{} color too neon/dark: {:x}", name, hex);
    }
    assert_eq!(tool_color("unknown"), None);

    let mut view = fixture_view();
    view.apply_event("a1", &EngineEvent::ToolCall { name: "bash".into(), arguments: args.into() });
    view.apply_event("a1", &EngineEvent::ToolCall { name: "read".into(), arguments: r#"{"path":"/repo/src/main.rs"}"#.into() });
    let lines = view.transcript_lines();
    assert_eq!(lines[0].kind, TranscriptKind::ToolCall);
    assert_eq!(lines[0].text, display);
    assert_eq!(lines[1].kind, TranscriptKind::ToolCall);
    assert_eq!(lines[1].text, "read /repo/src/main.rs");
}

#[test]
fn ask_user_tool_call_line_is_not_rendered_as_text() {
    let args = r#"{"question":"x"}"#;
    assert_eq!(tool_call_display("ask_user", args), "");
    let msgs = vec![Message {
        role: "assistant".into(),
        content: None,
        tool_calls: Some(vec![ordust::ToolCall {
            id: "c1".into(),
            kind: "function".into(),
            function: ordust::FunctionCall {
                name: "ask_user".into(),
                arguments: args.into(),
            },
        }]),
        tool_call_id: None,
        name: None,
        reasoning: None, images: None,
    }];
    let lines = ordust::gui::model::messages_to_lines(&msgs);
    assert!(lines.is_empty(), "{:?}", lines);
    assert!(!lines.iter().any(|l| l.text.contains("ask_user")));
}

#[test]
fn list_reports_item_bounds_and_hit_tests_y() {
    let list = new_list(5);
    follow_list(&list);
    assert_eq!(list.item_count(), 5);
    assert_eq!(line_bounds(0, &list), None);
    assert_eq!(item_at_y(12.0, 0, &list), 0);
}

#[test]
fn pixel_scroll_moves_smoothly_over_long_wrapped_messages() {
    let list = new_list(7);
    follow_list(&list);
    let viewport = 240.0;
    let step = 30.0;
    for _ in 0..40 {
        let before = list.logical_scroll_top();
        list.scroll_by(gpui::px(-step));
        let after = list.logical_scroll_top();
        assert!(after.item_ix <= before.item_ix, "scrolling up must not move down");
        assert!(before.item_ix.saturating_sub(after.item_ix) <= 2, "scroll jump larger than delta");
    }
    reengage_follow(&list);
    assert!(list.is_following_tail());
    for _ in 0..40 {
        let before = list.logical_scroll_top();
        list.scroll_by(gpui::px(step));
        let after = list.logical_scroll_top();
        assert!(after.item_ix >= before.item_ix, "scrolling down must not move up");
        assert!(after.item_ix.saturating_sub(before.item_ix) <= 2, "scroll jump larger than delta");
    }
    list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: gpui::px(0.0) });
    assert_eq!(list.logical_scroll_top().item_ix, 0);
    assert!(!list.is_following_tail());
    assert!(viewport > 0.0);
}

#[test]
fn drag_copies_exact_message_and_shows_copied_in_status_bar() {
    let mut view = fixture_view();
    let user_text = "a long user prompt ".repeat(30);
    view.apply_event("a1", &EngineEvent::UserPrompt(user_text.clone()));
    view.apply_event("a1", &EngineEvent::TextDelta("first answer".into()));
    view.apply_event("a1", &EngineEvent::Notice("a notice".into()));
    view.apply_event("a1", &EngineEvent::TextDelta("second answer".into()));

    view.start_selection(0);
    view.extend_selection(2);
    let copied = view.copy_drag_selection();
    assert_eq!(copied, format!("{}\nfirst answer\na notice", user_text));
    assert_eq!(view.selection_range(), None);
    assert_eq!(view.status_line, "copied");
    assert!(status_bar_text(&view).contains("copied"));

    assert_eq!(view.copy_line(2), "a notice");
    assert_eq!(view.selection_range(), Some((2, 2)));

    let lines = view.transcript_lines();
    assert_eq!(lines[3].text, "second answer");
}

#[test]
fn wrapped_user_text_copies_without_you_prefix_or_soft_breaks() {
    let mut view = fixture_view();
    let raw = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(3);
    let messages = vec![Message {
        role: "user".into(),
        content: Some(raw.clone()),
        tool_calls: None,
        tool_call_id: None,
        name: None,
        reasoning: None, images: None,
    }];
    view.transcripts.insert("a1".into(), ordust::gui::model::messages_to_lines(&messages));
    let rendered = soft_break_long_tokens(&raw, SOFT_BREAK_CAP);
    assert_ne!(rendered, raw);
    assert!(rendered.contains('\u{200b}'));
    let copied = view.copy_line(0);
    assert_eq!(copied, raw);
    assert!(!copied.contains('\u{200b}'));
    assert!(!copied.starts_with("you"));
}

#[test]
fn model_transcript_lines_still_contain_user_and_assistant() {
    let msgs = vec![
        Message { role: "user".into(), content: Some("question".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None },
        Message { role: "assistant".into(), content: Some("answer".into()), tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None },
    ];
    let lines = ordust::gui::model::messages_to_lines(&msgs);
    assert_eq!(lines, vec![
        TranscriptLine { kind: TranscriptKind::User, text: "question".into() },
        TranscriptLine { kind: TranscriptKind::Assistant, text: "answer".into() },
    ]);
}
