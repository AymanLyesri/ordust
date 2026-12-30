use ordust::gui::model::{
    format_tree_row, git_branch, hit_test, tree_detail_line, AGENT_ROW_HEIGHT, ClickTarget, GuiState,
    KeyInput, LayoutGeometry, State, TreeRow, Workspace,
};
use std::fs;
use std::path::PathBuf;

const CAP: usize = 60_000;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn agent(id: &str, name: &str, parent: Option<&str>, ws: &str, status: &str, created: u64, cwd: &str) -> ordust::Agent {
    ordust::Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent.map(str::to_string),
        workspace: ws.into(),
        cwd: cwd.into(),
        status: status.into(),
        session_file: format!("/tmp/ordust-scratch/sessions/{}.jsonl", id),
        created,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false, ..Default::default()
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

fn row_y(rows: &[TreeRow], idx: usize) -> f32 {
    let mut y = 44.0;
    for r in rows.iter().take(idx) {
        y += match r { TreeRow::Agent { .. } => AGENT_ROW_HEIGHT, _ => 30.0 };
    }
    y + 5.0
}

fn detail_y(rows: &[TreeRow], idx: usize) -> f32 {
    let mut y = 44.0;
    for r in rows.iter().take(idx) {
        y += match r { TreeRow::Agent { .. } => AGENT_ROW_HEIGHT, _ => 30.0 };
    }
    y + AGENT_ROW_HEIGHT - 6.0
}

#[test]
fn tree_geometry_emits_parents_before_descendants_to_depth_three() {
    let state_dir = sandbox("gui-geometry");
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None }],
        agents: vec![
            agent("a", "worker-a", None, "w1", "idle", 1, "/work/wt"),
            agent("b", "worker-b", Some("a"), "w1", "idle", 2, "/work/wt"),
            agent("z", "worker-z", Some("a"), "w1", "idle", 3, "/work/wt"),
            agent("c", "worker-c", Some("b"), "w1", "idle", 4, "/work/wt"),
            agent("y", "worker-y", Some("b"), "w1", "idle", 5, "/work/wt"),
            agent("d", "worker-d", Some("c"), "w1", "idle", 6, "/work/wt"),
        ], ..Default::default()
    };
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let titles: Vec<String> = view.rows.iter().map(|r| format_tree_row(r, 0)).collect();
    assert_eq!(titles, vec![
        "▾ proj (6)",
        "○ worker-a:01",
        "○ worker-b:01",
        "○ worker-c:01",
        "○ worker-d:01",
        "○ worker-y:01",
        "○ worker-z:01",
    ]);
    let depths: Vec<usize> = view.rows.iter().filter_map(|r| match r {
        TreeRow::Agent { depth, .. } => Some(*depth),
        _ => None,
    }).collect();
    assert_eq!(depths, vec![0, 1, 2, 3, 2, 1]);
    let details: Vec<String> = view.rows.iter()
        .filter_map(tree_detail_line).collect();
    assert_eq!(details, vec!["wt", "wt", "wt", "wt", "wt", "wt"]);
}

#[test]
fn sibling_order_uses_status_role_label_then_created() {
    let state_dir = sandbox("gui-order");
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None }],
        agents: vec![
            agent("o-x", "other-x", None, "w1", "pending", 7, "/work/wt"),
            agent("w-z", "worker-z", None, "w1", "idle", 1, "/work/wt"),
            agent("s-a", "scout-a", None, "w1", "done", 2, "/work/wt"),
            agent("w-a2", "worker-a", None, "w1", "working", 20, "/work/wt"),
            agent("w-a1", "Worker-A", None, "w1", "working", 10, "/work/wt"),
            agent("r-b", "reviewer-b", None, "w1", "error", 4, "/work/wt"),
            agent("f-b", "foreman-b", None, "w1", "blocked", 5, "/work/wt"),
            agent("f-a", "foreman-a", None, "w1", "blocked", 6, "/work/wt"),
            agent("p-a", "planner-a", None, "w1", "working", 8, "/work/wt"),
            agent("w-b", "worker-b", None, "w1", "working", 3, "/work/wt"),
        ], ..Default::default()
    };
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let ids: Vec<&str> = view.rows.iter().filter_map(|r| match r {
        TreeRow::Agent { agent, .. } => Some(agent.id.as_str()),
        _ => None,
    }).collect();
    assert_eq!(ids, vec!["f-a", "f-b", "r-b", "p-a", "w-a1", "w-a2", "w-b", "s-a", "w-z", "o-x"]);
}

#[test]
fn worktree_detail_shows_home_basename_and_cached_git_branch() {
    use std::process::Command;
    let state_dir = sandbox("gui-worktree");
    let repo = sandbox("gui-git");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["symbolic-ref", "HEAD", "refs/heads/feature-tree"])
        .current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.email", "test@example.com"])
        .current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.name", "Test"])
        .current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["commit", "--allow-empty", "-q", "-m", "init"])
        .current_dir(&repo).status().unwrap().success());
    let repo_str = repo.to_str().unwrap();
    assert_eq!(git_branch(repo_str), Some("feature-tree".into()));
    assert!(Command::new("git").args(["symbolic-ref", "HEAD", "refs/heads/other"])
        .current_dir(&repo).status().unwrap().success());
    assert_eq!(git_branch(repo_str), Some("feature-tree".into()), "branch lookup must be cached per cwd");

    let home = std::env::var("HOME").unwrap();
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: repo_str.into(), system_prompt: None }],
        agents: vec![
            agent("h", "home-root", None, "w1", "idle", 1, &home),
            agent("g", "git-root", None, "w1", "idle", 2, repo_str),
            agent("p", "plain-root", None, "w1", "idle", 3, "/work/wt"),
        ], ..Default::default()
    };
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let details: Vec<String> = view.rows.iter().filter_map(tree_detail_line).collect();
    let home_detail = match git_branch(&home) {
        Some(b) => format!("~ · {}", b),
        None => "~".into(),
    };
    assert_eq!(details, vec![
        format!("{} · feature-tree", repo.file_name().unwrap().to_str().unwrap()),
        home_detail,
        "wt".into(),
    ]);
}

#[test]
fn tree_labels_and_worktree_text_truncate_at_80_codepoints() {
    let state_dir = sandbox("gui-truncate");
    let name = "n".repeat(100);
    let dir = format!("/work/{}", "c".repeat(100));
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: dir.clone(), system_prompt: None }],
        agents: vec![agent("a", &name, None, "w1", "idle", 1, &dir)], ..Default::default()
    };
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    assert_eq!(format_tree_row(&view.rows[1], 0), format!("○ {}", "n".repeat(80)));
    assert_eq!(tree_detail_line(&view.rows[1]).unwrap(), "c".repeat(80));
}

#[test]
fn collapse_hides_descendants_and_hit_test_ignores_hidden_and_gap_rows() {
    let state_dir = sandbox("gui-collapse-deep");
    let state = State {
        ui: Default::default(),
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None },
            Workspace { id: "w2".into(), name: "other".into(), path: "/work/wt".into(), system_prompt: None },
        ],
        agents: vec![
            agent("a", "worker-a", None, "w1", "idle", 1, "/work/wt"),
            agent("b", "worker-b", Some("a"), "w1", "idle", 2, "/work/wt"),
            agent("c", "worker-c", Some("b"), "w1", "idle", 3, "/work/wt"),
            agent("x", "worker-x", None, "w2", "idle", 4, "/work/wt"),
        ], ..Default::default()
    };
    let mut view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let expanded = view.rows.len();
    assert_eq!(expanded, 7);
    let g = geom(expanded);
    assert_eq!(hit_test(100.0, row_y(&view.rows, 3), &g, &view.rows), ClickTarget::SidebarRow(3));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 4), &g, &view.rows), ClickTarget::None);

    view.toggle_collapse("w1");
    assert_eq!(view.rows.len(), 4);
    assert!(matches!(&view.rows[0], TreeRow::Workspace { collapsed: true, .. }));
    assert!(matches!(&view.rows[1], TreeRow::Gap));
    let g2 = geom(view.rows.len());
    assert_eq!(hit_test(100.0, row_y(&view.rows, 2), &g2, &view.rows), ClickTarget::SidebarRow(2));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 1), &g2, &view.rows), ClickTarget::None);
    assert_eq!(hit_test(100.0, 44.0 + 30.0 + 30.0 + 30.0 + AGENT_ROW_HEIGHT + 5.0, &g2, &view.rows), ClickTarget::None);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(2)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "x");
    assert_eq!(view.handle_key(key("up")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected, 2);
    assert_eq!(view.handle_key(key("up")), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected, 0, "keyboard navigation skips gap rows");
}

#[test]
fn linked_tree_places_child_below_parent_even_when_status_and_workspace_disagree() {
    let state_dir = sandbox("gui-linked");
    let state = State {
        ui: Default::default(),
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None },
            Workspace { id: "w2".into(), name: "other".into(), path: "/work/wt".into(), system_prompt: None },
        ],
        agents: vec![
            agent("smoke", "worker-smoke", Some("angel"), "w2", "working", 3, "/work/wt"),
            agent("angel", "angel", None, "w1", "done", 1, "/work/wt"),
            agent("fix", "worker-fix", Some("angel"), "w1", "idle", 4, "/work/wt"),
            agent("orphan", "scout-orphan", Some("missing"), "w1", "working", 2, "/work/wt"),
        ], ..Default::default()
    };
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let entries: Vec<(usize, &str)> = view.rows.iter().filter_map(|r| match r {
        TreeRow::Agent { agent, depth, .. } => Some((*depth, agent.id.as_str())),
        _ => None,
    }).collect();
    let pos = |id: &str| entries.iter().position(|(_, x)| *x == id).expect(id);
    assert!(pos("angel") < pos("smoke"), "parent must precede child: {:?}", entries);
    assert!(pos("angel") < pos("fix"), "parent must precede child: {:?}", entries);
    assert_eq!(entries[pos("smoke")].0, 1, "child must be inside parent panel");
    assert_eq!(entries[pos("fix")].0, 1, "child must be inside parent panel");
    assert!(entries.iter().any(|(_, id)| *id == "orphan"), "orphans stay roots");
    assert_eq!(entries[pos("orphan")].0, 0);
}

#[test]
fn click_on_agent_title_or_detail_line_selects_that_agent() {
    let state_dir = sandbox("gui-click-lines");
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None }],
        agents: vec![
            agent("a", "worker-a", None, "w1", "idle", 1, "/work/wt"),
            agent("b", "worker-b", Some("a"), "w1", "idle", 2, "/work/wt"),
            agent("c", "worker-c", Some("b"), "w1", "idle", 3, "/work/wt"),
        ], ..Default::default()
    };
    let mut view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    let g = geom(view.rows.len());
    let idx = 3;
    assert_eq!(hit_test(100.0, row_y(&view.rows, idx), &g, &view.rows), ClickTarget::SidebarRow(idx));
    assert_eq!(view.click_target(ClickTarget::SidebarRow(idx)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "c");

    view.select_agent("a");
    assert_eq!(hit_test(100.0, detail_y(&view.rows, idx), &g, &view.rows), ClickTarget::SidebarRow(idx));
    assert_eq!(view.click_target(ClickTarget::SidebarRow(idx)), ordust::gui::model::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "c");
}

#[test]
fn resumed_agent_updates_row_in_place_without_adding_a_row() {
    use std::collections::HashSet;

    let state_dir = sandbox("gui-resume-in-place");
    let mut state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None }],
        agents: vec![
            agent("a", "worker-one", None, "w1", "error", 1, "/work/wt"),
        ], ..Default::default()
    };
    let active = HashSet::new();
    let mut view = GuiState::with_model(state.clone(), &state_dir, "fake-model", CAP);
    let agent_rows = |v: &GuiState| v.rows.iter()
        .filter_map(|r| match r {
            TreeRow::Agent { agent, .. } => Some((agent.id.clone(), agent.status.clone())),
            _ => None,
        }).collect::<Vec<_>>();
    assert_eq!(agent_rows(&view), vec![("a".into(), "error".into())]);

    for status in ["working", "done"] {
        let mut disk = state.clone();
        disk.agents[0].status = status.into();
        ordust::save_state(&state_dir, &disk).unwrap();
        let disk = ordust::load_state(&state_dir).unwrap();
        assert!(ordust::state::merge_external_state(&mut state, &disk, &active));
        view.refresh_state(state.clone());
        assert_eq!(agent_rows(&view), vec![("a".into(), status.into())]);
    }
    assert_eq!(view.rows.len(), 2);
}

#[test]
fn tree_reflects_backend_additions_updates_and_deletions() {
    use std::collections::HashSet;

    let state_dir = sandbox("gui-backend-roundtrip");
    let ws = Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None, ..Default::default() };
    let mut local = State {
        ui: Default::default(),
        workspaces: vec![ws],
        agents: vec![agent("keep", "worker-keep", None, "w1", "idle", 1, "/work/wt")], ..Default::default()
    };
    let active = HashSet::new();
    let mut view = GuiState::with_model(local.clone(), &state_dir, "fake-model", CAP);
    let agent_rows = |v: &GuiState| v.rows.iter()
        .filter_map(|r| match r {
            TreeRow::Agent { agent, .. } => Some((agent.id.clone(), agent.name.clone(), agent.status.clone())),
            _ => None,
        }).collect::<Vec<_>>();
    assert_eq!(agent_rows(&view), vec![("keep".into(), "worker-keep".into(), "idle".into())]);

    let mut disk = local.clone();
    disk.agents.push(agent("added", "worker-added", None, "w1", "working", 2, "/work/wt"));
    ordust::save_state(&state_dir, &disk).unwrap();
    let disk = ordust::load_state(&state_dir).unwrap();
    assert!(ordust::state::merge_external_state(&mut local, &disk, &active));
    view.refresh_state(local.clone());
    assert_eq!(agent_rows(&view), vec![
        ("added".into(), "worker-added".into(), "working".into()),
        ("keep".into(), "worker-keep".into(), "idle".into()),
    ]);

    for status in ["done", "idle"] {
        let mut disk = local.clone();
        disk.agents.iter_mut().find(|a| a.id == "added").unwrap().status = status.into();
        ordust::save_state(&state_dir, &disk).unwrap();
        let disk = ordust::load_state(&state_dir).unwrap();
        assert!(ordust::state::merge_external_state(&mut local, &disk, &active));
        view.refresh_state(local.clone());
        assert_eq!(agent_rows(&view), vec![
            ("added".into(), "worker-added".into(), status.into()),
            ("keep".into(), "worker-keep".into(), "idle".into()),
        ]);
    }

    let mut disk = local.clone();
    disk.agents.retain(|a| a.id != "added");
    ordust::save_state(&state_dir, &disk).unwrap();
    let disk = ordust::load_state(&state_dir).unwrap();
    assert!(ordust::state::merge_external_state(&mut local, &disk, &active));
    view.refresh_state(local);
    assert_eq!(agent_rows(&view), vec![("keep".into(), "worker-keep".into(), "idle".into())]);
    assert_eq!(view.rows.len(), 2);
}

#[test]
fn retire_removal_drops_selected_row_and_keeps_locally_active_agent() {
    use std::collections::HashSet;

    let state_dir = sandbox("gui-retire-selected");
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/wt".into(), system_prompt: None }],
        agents: vec![
            agent("retired", "worker-slice", None, "w1", "idle", 1, "/work/wt"),
            agent("live", "worker-live", None, "w1", "working", 2, "/work/wt"),
            agent("other", "worker-other", None, "w1", "idle", 3, "/work/wt"),
        ], ..Default::default()
    };
    let active = HashSet::from(["live".to_string()]);
    let mut view = GuiState::with_model(state.clone(), &state_dir, "fake-model", CAP);
    assert!(view.select_agent("retired"));
    assert_eq!(view.selected_agent().unwrap().id, "retired");

    let mut disk = state;
    disk.agents.retain(|a| a.name != "worker-slice");
    ordust::save_state(&state_dir, &disk).unwrap();
    let disk = ordust::load_state(&state_dir).unwrap();
    assert!(ordust::state::merge_external_state(&mut view.state, &disk, &active));
    view.refresh_state(view.state.clone());
    let ids: Vec<&str> = view.rows.iter().filter_map(|r| match r {
        TreeRow::Agent { agent, .. } => Some(agent.id.as_str()),
        _ => None,
    }).collect();
    assert_eq!(ids, vec!["live", "other"]);
    assert_eq!(view.selected, 0, "selection falls back to workspace row");
    assert!(view.selected_workspace().is_some());
    assert!(view.selected < view.rows.len());
}

#[test]
fn paused_status_uses_distinct_glyph_and_holds_no_active_descendants() {
    use ordust::gui::model::{status_glyph, tree_rows, waiting_descendants};
    assert_eq!(status_glyph("paused"), "\u{2016}");
    let state_dir = sandbox("gui-paused-status");
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None }],
        agents: vec![
            agent("a1", "angel", None, "w1", "paused", 1, "/work/proj"),
            agent("a2", "worker", Some("a1"), "w1", "paused", 2, "/work/proj"),
        ], ..Default::default()
    };
    assert_eq!(waiting_descendants(&state, &state.agents[0]), 0);
    let view = GuiState::with_model(state.clone(), &state_dir, "fake-model", CAP);
    assert_eq!(format_tree_row(&view.rows[1], 0), "\u{2016} angel:01");
    assert_eq!(format_tree_row(&view.rows[2], 0), "\u{2016} worker:01");
    assert!(tree_rows(&state, &Default::default()).iter().any(|r| matches!(r,
        TreeRow::Agent { agent, .. } if agent.status == "paused")));
    let (left, _, _, _) = ordust::gui::model::status_bar_parts(&view);
    assert!(left.contains("paused"), "{}", left);
}

#[test]
fn sidebar_ref_label_keeps_name_and_greyed_generation_within_cap() {
    use ordust::gui::model::{agent_label_parts, format_tree_row};
    use ordust::state::{agent_ref, parse_ref, resolve_ref};
    let state_dir = sandbox("gui-ref-label");
    let mut a = agent("a1", "worker-compact-pi", None, "w1", "idle", 1, "/work/proj");
    a.generation = 12;
    let (name, id) = agent_label_parts(&a);
    assert_eq!(name, "worker-compact-pi");
    assert_eq!(id, "12");
    assert_eq!(agent_ref(&a), "worker-compact-pi:12");
    assert_eq!(parse_ref("worker-compact-pi:12").unwrap(), ("worker-compact-pi", 12));
    assert_eq!(parse_ref("angel:01").unwrap(), ("angel", 1));
    assert!(parse_ref("angel").is_err());
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None }],
        agents: vec![a], ..Default::default()
    };
    assert_eq!(resolve_ref(&state, "worker-compact-pi:12").unwrap().id, "a1");
    assert!(resolve_ref(&state, "worker-compact-pi:01").is_err());
    let view = GuiState::with_model(state, &state_dir, "fake-model", CAP);
    assert_eq!(format_tree_row(&view.rows[1], 0), "\u{25cb} worker-compact-pi:12");
    let mut long = agent("a2", &"n".repeat(90), None, "w1", "idle", 2, "/work/proj");
    long.generation = 3;
    let (name, id) = agent_label_parts(&long);
    assert_eq!(name.chars().count() + id.chars().count() + 1, ordust::gui::model::MAX_TREE_TEXT);
    assert_eq!(id, "03");
}
