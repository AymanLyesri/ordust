use ordust::gui::model::{format_tree_row, needs_attention, status_bar_text, TreeRow, WAITING_GLYPH};
use ordust::{Agent, GuiState, State, Workspace};
use std::path::PathBuf;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sessions")).unwrap();
    root.join("state")
}

fn fixture() -> State {
    let mk = |id: &str, name: &str, parent: Option<&str>, ws: &str, status: &str, created: u64| Agent {
        id: id.into(), name: name.into(), parent_id: parent.map(str::to_string), workspace: ws.into(),
        cwd: "/work/proj".into(), status: status.into(), session_file: format!("/tmp/ordust-scratch/{}.jsonl", id),
        created, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
        pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0,
        reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    };
    State {
        ui: Default::default(),
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None, acceptance_cmd: None, verify: None },
            Workspace { id: "w2".into(), name: "other".into(), path: "/work/other".into(), system_prompt: None, acceptance_cmd: None, verify: None },
        ],
        agents: vec![
            mk("a1", "root-name", None, "w1", "working", 1),
            mk("a2", "child-name", Some("a1"), "w1", "working", 2),
            mk("b1", "other-root", None, "w2", "error", 3),
        ],
    }
}

#[test]
fn status_bar_reports_usage_and_badges_stay_error_only() {
    let state_dir = sandbox("gui-usage");
    let mut state = fixture();
    state.agents[0].prompt_tokens = 120;
    state.agents[0].completion_tokens = 34;
    state.agents[0].status = "idle".into();
    state.agents[1].prompt_tokens = 900;
    state.agents[1].completion_tokens = 77;
    let mut view = GuiState::with_model(state, &state_dir, "real-model", 400);
    view.sync_queued([("a1".into(), 2)].into_iter().collect());
    let text = status_bar_text(&view);
    assert!(text.contains("deepseek-v4.1-flash"), "{}", text);
    assert!(text.contains("idle"), "{}", text);
    assert!(text.contains("↑120 ↓34"), "{}", text);
    assert!(text.contains("ctx ") && text.contains("/400"), "{}", text);
    assert!(text.contains("2 queued"), "{}", text);
    assert!(text.contains("/work/proj"), "{}", text);
    assert!(!text.contains('\n'));

    assert_eq!(format_tree_row(&view.rows[1], 2), format!("{} root-name  2 queued", WAITING_GLYPH));
    assert_eq!(needs_attention("idle"), None);
    assert_eq!(format_tree_row(&view.rows[5], 0), "✗ other-root  error");
    view.toggle_collapse("w1");
    assert!(matches!(&view.rows[0], TreeRow::Workspace { agent_count: 2, .. }));
    view.toggle_collapse("w1");
    view.refresh_state(view.state.clone());
    assert!(matches!(&view.rows[0], TreeRow::Workspace { agent_count: 2, .. }));
    assert!(matches!(&view.rows[4], TreeRow::Workspace { agent_count: 1, .. }));
}
