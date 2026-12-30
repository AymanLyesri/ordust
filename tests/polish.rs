use ordust::config::{resolve, CliOverrides};
use ordust::gui::model::{
    follow_list, format_tree_row_at, item_at_y, line_needs_toggle, matching_lines, new_list, status_bar_text,
    status_glyph_at, GuiState, TranscriptLine, TranscriptKind,
};
use ordust::pricing::{estimate_cost, parse_pricing, Pricing};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Sandbox(root)
}

fn state() -> ordust::State {
    ordust::State {
        ui: Default::default(),
        agents: vec![ordust::Agent {
            id: "a1".into(),
            name: "root".into(),
            parent_id: None,
            workspace: "w1".into(),
            cwd: "/work/proj".into(),
            status: "working".into(),
            session_file: String::new(),
            created: 1,
            prompt_tokens: 1_000_000,
            completion_tokens: 500_000,
            pending_question: None, pending_options: Vec::new(),
            pending_approval: None,
            token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
        }],
        workspaces: vec![ordust::Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: "/work/proj".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
    }
}

#[test]
fn spinner_frames_rotate_only_for_working_agents() {
    let sb = sandbox("spinner");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    assert_eq!(status_glyph_at("working", 0), "●");
    assert_ne!(status_glyph_at("working", 1), status_glyph_at("working", 0));
    assert_eq!(status_glyph_at("done", 3), "✓");
    assert_eq!(status_glyph_at("idle", 3), "○");

    assert!(view.advance_spinner());
    assert_eq!(view.spinner_tick, 1);
    assert!(format_tree_row_at(&view.rows[1], 0, view.spinner_tick)
        .starts_with(status_glyph_at("working", view.spinner_tick)));
    let bar = status_bar_text(&view);
    assert!(bar.contains(status_glyph_at("working", view.spinner_tick)), "{}", bar);
    assert!(bar.contains("working"), "{}", bar);

    view.state.agents[0].status = "done".into();
    view.refresh_state(view.state.clone());
    assert!(!view.advance_spinner());
    assert_eq!(view.spinner_tick, 0);
    assert_eq!(status_bar_text(&view), status_bar_text(&view));
}

#[test]
fn gpui_list_tracks_follow_scroll_search_and_selection_with_large_transcript() {
    let sb = sandbox("virtual");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    let lines: Vec<TranscriptLine> = (0..5000)
        .map(|i| TranscriptLine { kind: TranscriptKind::Assistant, text: format!("line {}", i) })
        .collect();
    view.transcripts.insert("a1".into(), lines.clone());
    view.sync_transcript_list();
    follow_list(&view.transcript_list);
    assert_eq!(view.transcript_list.item_count(), 5000);
    assert!(view.is_following_output());

    let picked = 4997;
    view.start_selection(picked);
    view.extend_selection(picked + 2);
    assert_eq!(view.selection_range(), Some((picked, picked + 2)));
    assert_eq!(view.copied_text(), format!("line {}\nline {}\nline {}", picked, picked + 1, picked + 2));

    view.open_search();
    view.set_search_query("line 4999".into());
    assert_eq!(view.current_match(), Some(4999));
    assert_eq!(view.transcript_list.logical_scroll_top().item_ix, 4999);
    assert!(!view.is_following_output());
    assert_eq!(matching_lines(&lines, "line 48").len(), 111);
    view.close_search();
    assert!(view.is_following_output());

    let probe = new_list(5000);
    assert_eq!(probe.item_count(), 5000);
}

#[test]
fn transcript_sync_detects_appends_replacements_and_whole_transcript_swaps() {
    let sb = sandbox("sync-basic");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    let lines: Vec<TranscriptLine> = (0..10)
        .map(|i| TranscriptLine { kind: TranscriptKind::Assistant, text: format!("line {}", i) })
        .collect();
    view.transcripts.insert("a1".into(), lines.clone());
    view.sync_transcript_list();
    assert_eq!(view.transcript_list.item_count(), 10);
    assert_eq!(view.transcript_sync.splices, 1);

    view.apply_event("a1", &ordust::EngineEvent::TextDelta(" more".into()));
    view.sync_transcript_list();
    assert_eq!(view.transcript_sync.remeasures, 1);
    assert_eq!(view.transcript_list.item_count(), 10);

    view.apply_event("a1", &ordust::EngineEvent::Notice("appended".into()));
    view.sync_transcript_list();
    assert_eq!(view.transcript_sync.splices, 2);
    assert_eq!(view.transcript_list.item_count(), 11);

    let replacement: Vec<TranscriptLine> = (0..3)
        .map(|i| TranscriptLine { kind: TranscriptKind::User, text: format!("new {}", i) })
        .collect();
    view.transcripts.insert("a1".into(), replacement);
    view.replace_transcript_list();
    assert_eq!(view.transcript_list.item_count(), 3);
    assert_eq!(view.transcript_sync.resets, 1);
}

#[test]
fn per_line_toggle_check_borrows_slice_without_cloning_transcript() {
    let sb = sandbox("toggle-borrow");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    let big = "x".repeat(600);
    let lines: Vec<TranscriptLine> = (0..1000).map(|i| TranscriptLine {
        kind: if i % 2 == 0 { TranscriptKind::ToolResult } else { TranscriptKind::Assistant },
        text: if i % 2 == 0 { format!("bash {}: {}", i, big) } else { format!("answer {}", i) },
    }).collect();
    view.transcripts.insert("a1".into(), lines.clone());

    let start = std::time::Instant::now();
    let mut hits = 0;
    for i in 0..lines.len() {
        if line_needs_toggle(&lines, i) { hits += 1; }
    }
    let elapsed = start.elapsed();
    assert_eq!(hits, 500);
    assert!(elapsed < std::time::Duration::from_millis(200), "per-line borrow check too slow: {:?}", elapsed);
    assert_eq!(view.line_needs_toggle(0), true);
    assert_eq!(view.line_needs_toggle(1), false);
    assert!(view.toggle_line_expand(0));
    assert!(!view.toggle_line_expand(1));
}

#[test]
fn large_transcript_follow_search_and_pin_behaviour() {
    let sb = sandbox("window-large");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    let big = "payload ".repeat(80);
    let lines: Vec<TranscriptLine> = (0..600).map(|i| TranscriptLine {
        kind: TranscriptKind::Assistant,
        text: format!("line {} {}", i, if i == 450 { "NEEDLE" } else { &big }),
    }).collect();
    view.transcripts.insert("a1".into(), lines.clone());
    view.sync_transcript_list();
    follow_list(&view.transcript_list);

    assert_eq!(view.transcript_list.item_count(), 600);
    assert!(view.is_following_output());
    assert_eq!(view.transcript_list.logical_scroll_top().item_ix, 600);

    view.set_search_query("NEEDLE".into());
    assert_eq!(view.current_match(), Some(450));
    assert_eq!(view.transcript_list.logical_scroll_top().item_ix, 450);
    assert!(!view.is_following_output());
    assert_eq!(view.search_matches(), vec![450]);

    view.close_search();
    assert!(view.is_following_output());
    view.user_scroll_output(-100.0);
    assert!(!view.is_following_output());
    let pinned = view.transcript_list.logical_scroll_top().item_ix;
    assert!(pinned < 600);
    let count_before = view.transcript_sync.splices;
    view.apply_event("a1", &ordust::EngineEvent::Notice("new while pinned".into()));
    view.sync_transcript_list();
    assert!(view.transcript_sync.splices > count_before);
    assert_eq!(view.transcript_list.item_count(), 601);
    assert_eq!(view.transcript_list.logical_scroll_top().item_ix, pinned);
}

#[test]
fn estimator_symbols_are_absent_from_source() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden = [
        "transcript_band", "TRANSCRIPT_ROW_ESTIMATE", "TRANSCRIPT_ROW_GAP", "transcript_line_bounds",
        "visible_window", "TRANSCRIPT_LINE_HEIGHT", "TRANSCRIPT_OVERSCAN",
    ];
    fn walk(dir: &PathBuf, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { walk(&path, out); }
            else if path.extension().is_some_and(|e| e == "rs") { out.push(path); }
        }
    }
    let mut files = Vec::new();
    walk(&root, &mut files);
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for symbol in forbidden {
            assert!(!text.contains(symbol), "{} still contains {}", file.display(), symbol);
        }
    }
    let _ = item_at_y;
}

#[test]
fn pricing_parse_validates_and_cost_math_omitted_when_absent() {
    let sb = sandbox("pricing");
    let cfg = sb.0.join("config.json");
    let raw = serde_json::json!({
        "api_key": "k", "model": "m", "notifications": false,
        "pricing": {"m": {"input_per_mtok": 2.0, "output_per_mtok": 8.0}}
    });
    let parsed = parse_pricing(raw.get("pricing"), &cfg.display().to_string()).unwrap();
    assert_eq!(parsed.get("m"), Some(&Pricing { input_per_mtok: 2.0, output_per_mtok: 8.0, cache_read_per_mtok: None }));
    assert_eq!(estimate_cost(parsed.get("m"), 1_000_000, 500_000, 0), Some(6.0));
    assert_eq!(estimate_cost(None, 1_000_000, 500_000, 0), None);
    assert_eq!(estimate_cost(parsed.get("m"), 0, 0, 0), Some(0.0));

    for bad in [
        serde_json::json!([]),
        serde_json::json!({"m": {"input_per_mtok": "2"}}),
        serde_json::json!({"m": {"input_per_mtok": 2.0}}),
        serde_json::json!({"m": {"input_per_mtok": -1.0, "output_per_mtok": 8.0}}),
    ] {
        let err = parse_pricing(Some(&bad), &cfg.display().to_string()).unwrap_err();
        assert!(err.contains("pricing") && err.contains(&cfg.display().to_string()), "{}", err);
    }

    fs::write(&cfg, raw.to_string()).unwrap();
    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("ORDUST_CONFIG".into(), cfg.display().to_string());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert!(!resolved.config.notifications);
    assert_eq!(resolved.config.pricing.get("m").unwrap().output_per_mtok, 8.0);

    env.remove("ORDUST_CONFIG");
    env.insert("OPENAI_API_KEY".into(), "k".into());
    env.insert("ORDUST_MODEL".into(), "m".into());
    let defaults = resolve(CliOverrides::default(), &env).unwrap();
    assert!(defaults.config.notifications);
    assert!(defaults.config.pricing.is_empty());

    let mut view = GuiState::with_model(state(), &sb.0, "m", 1000);
    view.state.agents[0].model = Some("m".into());
    view.refresh_state(view.state.clone());
    assert!(status_bar_text(&view).contains("$—"));
    view.pricing = resolved.config.pricing;
    assert!(status_bar_text(&view).contains("$6.0000"), "{}", status_bar_text(&view));
    view.pricing.clear();
    assert!(status_bar_text(&view).contains("$—"));
}

#[test]
fn help_output_lists_every_subcommand_and_config_key() {
    let out = Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for token in [
        "ordust gui", "ordust run", "ordust tree", "--state-dir", "--permission-mode",
        "--provider", "ORDUST_PROVIDER", "--acceptance-timeout-s", "notifications", "pricing",
        "credential_file", "worktree_root", "editor_cmd", "headers", "ORDUST_CONFIG",
    ] {
        assert!(text.contains(token), "missing {} in help: {}", token, text);
    }
    assert!(!text.contains("\x1b[?1049h"));
}
