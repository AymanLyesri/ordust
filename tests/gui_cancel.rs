use ordust::gui::model::{
    hit_test, Action, ClickTarget, Focus, GuiState, KeyInput, LayoutGeometry, TreeRow,
    CARD_HEADER_HEIGHT, CARD_MARGIN,
};
use ordust::{Agent, State, Workspace};
use std::fs;
use std::path::PathBuf;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn agent(id: &str, name: &str, parent: Option<&str>, status: &str, created: u64) -> Agent {
    Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent.map(str::to_string),
        workspace: "w1".into(),
        cwd: "/work/proj".into(),
        status: status.into(),
        session_file: format!("/tmp/ordust-scratch/sessions/{}.jsonl", id),
        created,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None,
        pending_approval: None,
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0,
    }
}

fn fixture() -> State {
    State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None, acceptance_cmd: None, verify: None }],
        agents: vec![
            agent("a1", "root", None, "working", 1),
            agent("a2", "sibling", None, "idle", 2),
            agent("a3", "child", Some("a1"), "blocked", 3),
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

#[test]
fn stop_affordance_cancel_action_and_esc_rules() {
    let dir = sandbox("gui-stop");
    let mut view = GuiState::with_model(fixture(), &dir, "fake-model", 60_000);
    assert_eq!(view.selected_agent().unwrap().id, "a1");
    view.focus = Focus::Sidebar;

    let g = geom(view.rows.len());
    assert_eq!(hit_test(340.0, CARD_MARGIN + 10.0, &g, &view.rows), ClickTarget::CancelButton);
    assert_eq!(view.click_target(ClickTarget::CancelButton), Action::Cancel { agent_id: "a1".into() });
    assert_eq!(view.handle_key(key("escape")), Action::Cancel { agent_id: "a1".into() });

    view.set_input("draft".into());
    view.focus = Focus::Input;
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(view.input.is_empty());
    assert_eq!(view.focus, Focus::Sidebar);

    assert!(view.select_agent("a2"));
    assert_eq!(view.click_target(ClickTarget::CancelButton), Action::Redraw);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);

    assert!(view.select_agent("a3"));
    assert_eq!(view.handle_key(key("escape")), Action::Cancel { agent_id: "a3".into() });
    assert!(CARD_HEADER_HEIGHT > 0.0);
}

#[test]
fn remove_action_deletes_agent_and_descendants_and_moves_focus() {
    let dir = sandbox("gui-remove");
    let mut view = GuiState::with_model(fixture(), &dir, "fake-model", 60_000);
    view.focus = Focus::Sidebar;
    assert_eq!(view.handle_key(key("x")), Action::Remove { agent_id: "a1".into() });

    view.remove_from_view("a1");
    assert_eq!(view.state.agents.len(), 1);
    assert_eq!(view.state.agents[0].id, "a2");
    assert_eq!(view.selected_agent().unwrap().id, "a2");
    assert!(!view.transcripts.contains_key("a1"));
    assert!(!view.transcripts.contains_key("a3"));
    assert!(matches!(view.rows[1], TreeRow::Agent { .. }));
}
