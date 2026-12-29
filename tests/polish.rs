use ordust::config::{resolve, CliOverrides};
use ordust::gui::model::{
    format_tree_row_at, matching_lines, status_bar_text, status_glyph_at, visible_window,
    GuiState, TranscriptLine, TranscriptKind, TRANSCRIPT_LINE_HEIGHT, TRANSCRIPT_OVERSCAN,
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
fn virtualization_window_bounds_scroll_and_visible_selection_search() {
    assert_eq!(visible_window(5000, 5000, 30, TRANSCRIPT_OVERSCAN), (4962, 5000));
    assert_eq!(visible_window(5000, 0, 30, TRANSCRIPT_OVERSCAN), (0, 38));
    assert_eq!(visible_window(5000, 100, 30, 8), (62, 108));
    assert_eq!(visible_window(5, 5, 30, 8), (0, 5));
    assert_eq!(visible_window(0, 0, 30, 8), (0, 0));

    let sb = sandbox("virtual");
    let mut view = GuiState::with_model(state(), &sb.0, "fake-model", 1000);
    let lines: Vec<TranscriptLine> = (0..5000)
        .map(|i| TranscriptLine { kind: TranscriptKind::Assistant, text: format!("line {}", i) })
        .collect();
    view.transcripts.insert("a1".into(), lines.clone());
    view.follow_output();
    let (start, visible) = view.transcript_window(30);
    assert_eq!((start, visible.len()), (4962, 38));
    assert_eq!(visible.last().unwrap().text, "line 4999");
    assert!(visible.len() < lines.len() / 100);

    view.scroll_transcript(-100);
    assert_eq!(view.scroll, 4900);
    assert!(!view.auto_follow);
    let (start, visible) = view.transcript_window(30);
    assert!(start <= 4870 && visible.len() <= 30 + 2 * TRANSCRIPT_OVERSCAN);
    assert_eq!(view.visible_line_at_y(0.0, TRANSCRIPT_LINE_HEIGHT, 30), Some(start));
    assert_eq!(view.visible_line_at_y(25.0, TRANSCRIPT_LINE_HEIGHT, 30), Some(start + 1));
    assert_eq!(view.visible_line_at_y(10_000.0, TRANSCRIPT_LINE_HEIGHT, 30), Some(start + visible.len() - 1));

    let picked = start + 2;
    view.start_selection(picked);
    view.extend_selection(picked + 2);
    assert_eq!(view.selection_range(), Some((picked, picked + 2)));
    assert_eq!(view.copied_text(), format!("line {}\nline {}\nline {}", picked, picked + 1, picked + 2));

    view.open_search();
    view.set_search_query("line 4999".into());
    assert_eq!(view.current_match(), Some(4999));
    let local = matching_lines(&visible, "line 48");
    assert!(!local.is_empty());
    assert!(local.iter().all(|i| visible[*i].text.contains("line 48")));
    view.close_search();
    view.scroll_transcript(200);
    let (start, visible) = view.transcript_window(30);
    let local = matching_lines(&visible, "line 4999");
    assert_eq!(local.len(), 1);
    assert_eq!(start + local[0], 4999);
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
