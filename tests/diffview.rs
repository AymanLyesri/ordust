mod common;

use common::{sandbox, sse_response, tool_frame, text_frame, state_with, runtime, FakeServer, Reply, VecSink};
use ordust::diff::{diff_stats, format_diff_entry, parse_unified_diff, unified_diff, DiffClass, DIFF_MAX_HUNKS};
use ordust::gui::model::{
    diff_collapse_plan, matching_lines, message_prefix, messages_to_lines, tool_needs_toggle,
    EngineEvent, GuiState, TranscriptKind,
};
use ordust::gui::theme::{diff_color, DARK_PALETTE, LIGHT_PALETTE};
use ordust::run_agent_turn;
use std::fs;

fn contrast(fg: u32, bg: u32) -> f32 {
    let lum = |hex: u32| {
        let c = [(hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff].map(|v| {
            let s = v as f32 / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    };
    let (a, b) = (lum(fg), lum(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn unified_diff_pure_addition_is_green_with_line_numbers() {
    let old = "alpha\nbeta\n";
    let new = "alpha\nbeta\ngamma\ndelta\n";
    let text = unified_diff("src/a.rs", old, new);
    assert!(text.contains("--- a/src/a.rs"));
    assert!(text.contains("+++ b/src/a.rs"));
    assert!(text.contains("@@ -1,2 +1,4 @@"));
    let entries = parse_unified_diff(&text, 160).unwrap();
    for e in &entries {
        if e.marker == '+' {
            assert_eq!(e.class, DiffClass::Added);
        }
        if e.content == "gamma" {
            assert_eq!(e.new_no, Some(3));
            assert_eq!(e.old_no, None);
            assert!(format_diff_entry(e).contains(" + gamma"));
        }
    }
    assert_eq!(diff_stats(&entries), (2, 0));
}

#[test]
fn unified_diff_pure_deletion_is_red() {
    let text = unified_diff("notes.txt", "one\ntwo\nthree\n", "one\nthree\n");
    let entries = parse_unified_diff(&text, 160).unwrap();
    for e in &entries {
        if e.marker == '-' {
            assert_eq!(e.class, DiffClass::Deleted);
        }
    }
    let gone = entries.iter().find(|e| e.content == "two").unwrap();
    assert_eq!(gone.old_no, Some(2));
    assert_eq!(gone.new_no, None);
    assert_eq!(diff_stats(&entries), (0, 1));
}

#[test]
fn paired_change_block_is_modified_blue_with_context() {
    let old = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\n";
    let new = "l1\nl2\nl3\nOLD\nl5\nl6\nl7\nl8\n";
    let text = unified_diff("src/main.rs", old, new);
    let entries = parse_unified_diff(&text, 160).unwrap();
    let changed: Vec<_> = entries.iter().filter(|e| e.marker == '-' || e.marker == '+').collect();
    assert_eq!(changed.len(), 2);
    assert!(changed.iter().all(|e| e.class == DiffClass::Modified));
    assert_eq!(changed[0].old_no, Some(4));
    assert_eq!(changed[1].new_no, Some(4));
    assert!(entries.iter().any(|e| e.class == DiffClass::Context && e.content == "l1"));
    assert!(entries.iter().any(|e| e.class == DiffClass::Context && e.content == "l7"));
    assert!(text.contains("@@ -1,8 +1,8 @@"));
}

#[test]
fn large_diff_is_bounded_with_omitted_markers() {
    let old: String = (0..120).map(|i| format!("old {}\n", i)).collect();
    let new: String = (0..120).map(|i| format!("new {}\n", i)).collect();
    let text = unified_diff("big.txt", &old, &new);
    assert!(text.lines().count() <= DIFF_MAX_HUNKS * 65 + 20);
    assert!(text.contains("omitted"));
    assert!(parse_unified_diff(&text, 160).is_some());
}

#[test]
fn edit_and_write_tools_return_diffs_and_preserve_errors() {
    let sb = sandbox("diffview-tools");
    let cwd = sb.root.clone();
    fs::write(cwd.join("file.txt"), "a\nb\nc\n").unwrap();
    let tool_result = |frames: Vec<String>| {
        let server = FakeServer::start(vec![Reply::Raw(sse_response(&frames)), Reply::sse(&[text_frame("DONE", Some("stop"))])]);
        let rt = runtime(&server.url, state_with(&cwd, &sb.state), &sb.state, 60_000);
        let agent = rt.state.lock().unwrap().agents[0].clone();
        let mut sink = VecSink::default();
        assert_eq!(run_agent_turn(&rt, &agent, "do it", &mut sink).unwrap(), "DONE");
        sink.0.into_iter().find_map(|e| match e {
            EngineEvent::ToolResult { result, .. } => Some(result),
            _ => None,
        }).unwrap()
    };

    let result = tool_result(vec![tool_frame(0, Some("c1"), Some("edit"), Some(r#"{"path":"file.txt","old":"b","new":"B1\nB2"}"#), Some("tool_calls"))]);
    assert!(result.starts_with("edited "), "{}", result);
    assert!(result.contains("--- a/") && result.contains("@@ "), "{}", result);
    assert!(result.contains("-b") && result.contains("+B1") && result.contains("+B2"), "{}", result);
    let entries = parse_unified_diff(&result, 160).unwrap();
    assert!(entries.iter().any(|e| e.class == DiffClass::Modified));

    let result2 = tool_result(vec![tool_frame(0, Some("c2"), Some("write"), Some(r#"{"path":"file.txt","content":"a\nB3\nc\nd\n"}"#), Some("tool_calls"))]);
    assert!(result2.starts_with("wrote "), "{}", result2);
    assert!(result2.contains("-B1") && result2.contains("+B3") && result2.contains("+d"), "{}", result2);
    assert_eq!(parse_unified_diff(&result2, 160).unwrap()[0].class, DiffClass::Header);

    let err = tool_result(vec![tool_frame(0, Some("c3"), Some("edit"), Some(r#"{"path":"file.txt","old":"MISSING","new":"x"}"#), Some("tool_calls"))]);
    assert_eq!(err, "error: expected exactly 1 match for old text, found 0");
}

#[test]
fn transcript_model_and_live_events_expand_diff_lines() {
    let diff = unified_diff("a.txt", "one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n");
    let raw = format!("edited a.txt\n{}", diff);
    let msgs = vec![
        common::msg("user", Some("edit it")),
        common::msg("tool", Some(&raw)),
    ];
    let lines = messages_to_lines(&msgs);
    let diff_lines: Vec<_> = lines.iter().filter(|l| matches!(l.kind, TranscriptKind::Diff(_))).collect();
    assert!(diff_lines.len() >= 4, "{:?}", lines);
    assert!(diff_lines.iter().any(|l| l.kind == TranscriptKind::Diff(DiffClass::Modified) && l.text.contains("TWO")));
    assert!(diff_lines.iter().any(|l| l.kind == TranscriptKind::Diff(DiffClass::Added) && l.text.contains("four")));
    assert_eq!(message_prefix(TranscriptKind::Diff(DiffClass::Added)), "");
    assert!(tool_needs_toggle(&diff_lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")));

    let sb = sandbox("diffview-model");
    let state = state_with(&sb.root, &sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    view.apply_event("a1", &EngineEvent::ToolResult { name: "edit".into(), result: raw.clone() });
    let live = view.transcript_lines();
    assert!(view.tool_line_text(0).is_some_and(|t| t.contains("edited a.txt")));
    let changed = live.iter().position(|l| l.text.contains("TWO")).unwrap();
    assert!(view.tool_line_text(changed).is_some_and(|t| t.contains("TWO")));
    assert_eq!(live[0].kind, TranscriptKind::ToolResult);
    assert!(live.iter().any(|l| l.kind == TranscriptKind::Diff(DiffClass::Modified) && l.text.contains("TWO")));
    assert!(matching_lines(&live, "TWO").iter().any(|i| live[*i].kind == TranscriptKind::Diff(DiffClass::Modified)));
}

#[test]
fn dark_and_light_diff_colors_are_distinct_and_readable() {
    use DiffClass::*;
    for p in [DARK_PALETTE, LIGHT_PALETTE] {
        let added = diff_color(p, Added);
        let deleted = diff_color(p, Deleted);
        let modified = diff_color(p, Modified);
        assert_ne!(added, deleted);
        assert_ne!(added, modified);
        assert_ne!(deleted, modified);
        assert_ne!(modified, diff_color(p, Context));
        for token in [added, deleted, modified, diff_color(p, Context)] {
            assert!(contrast(token, p.tool_bg) >= 4.5, "low contrast {:#x} on {:#x}", token, p.tool_bg);
            assert!(contrast(token, p.card_bg) >= 4.5, "low contrast {:#x} on {:#x}", token, p.card_bg);
        }
    }
}

#[test]
fn generic_diff_result_renders_through_same_view_and_collapse_plan() {
    let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n";
    let raw = format!("bash git diff\n{}", diff);
    let msgs = vec![common::msg("tool", Some(&raw))];
    let lines = messages_to_lines(&msgs);
    assert_eq!(lines[0].kind, TranscriptKind::ToolResult);
    assert!(lines.iter().any(|l| l.kind == TranscriptKind::Diff(DiffClass::Modified) && l.text.ends_with("- old")));
    assert!(lines.iter().any(|l| l.kind == TranscriptKind::Diff(DiffClass::Modified) && l.text.ends_with("+ new")));

    let big = (0..45).map(|i| format!("+line {}", i)).collect::<Vec<_>>().join("\n");
    let big_raw = format!("bash git diff\n--- a/x\n+++ b/x\n@@ -1,0 +1,45 @@\n{}", big);
    let big_lines = messages_to_lines(&[common::msg("tool", Some(&big_raw))]);
    let (hidden, toggles) = diff_collapse_plan(&big_lines, &std::collections::HashSet::new());
    assert!(!hidden.is_empty());
    assert_eq!(toggles.len(), 1);
    assert!(toggles[0].2 > 0);
    let expanded = std::collections::HashSet::from([toggles[0].1]);
    let (hidden2, toggles2) = diff_collapse_plan(&big_lines, &expanded);
    assert!(hidden2.is_empty());
    assert_eq!(toggles2[0].2, 0);
}
