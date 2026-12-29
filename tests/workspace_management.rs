use crate::common;

use common::{config, sandbox, sse_response, FakeServer, Reply};
use ordust::gui::model::{format_tree_row, Action, ClickTarget, Focus, GuiState, InputAction, KeyInput, TreeRow};
use ordust::{create_worktree_workspace, load_state, open_workspace_editor, remove_workspace, rename_workspace, Agent, Config, Engine, State, Workspace};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn shifted(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: true }
}

fn type_text(view: &mut GuiState, text: &str) {
    for c in text.chars() {
        view.handle_key(KeyInput { key: c.to_string(), control: false, alt: false, shift: false });
    }
}

fn seed_state(state_dir: &Path) -> State {
    let state = State {
        ui: Default::default(),
        workspaces: vec![
            Workspace { id: "w1".into(), name: "alpha".into(), path: "/tmp/ordust-scratch/alpha".into(), system_prompt: None, acceptance_cmd: None, verify: None },
            Workspace { id: "w2".into(), name: "beta".into(), path: "/tmp/ordust-scratch/beta".into(), system_prompt: None, acceptance_cmd: None, verify: None },
        ],
        agents: vec![
            Agent {
                id: "a1".into(), name: "alpha".into(), parent_id: None, workspace: "w1".into(),
                cwd: "/tmp/ordust-scratch/alpha".into(), status: "idle".into(),
                session_file: state_dir.join("sessions/a1.jsonl").to_string_lossy().into_owned(),
                created: 1, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
                pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
            },
            Agent {
                id: "b1".into(), name: "beta".into(), parent_id: None, workspace: "w2".into(),
                cwd: "/tmp/ordust-scratch/beta".into(), status: "idle".into(),
                session_file: state_dir.join("sessions/b1.jsonl").to_string_lossy().into_owned(),
                created: 2, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
                pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
            },
        ],
    };
    ordust::save_state(state_dir, &state).unwrap();
    state
}

fn engine_for(cfg: &Config, state: State, state_dir: &Path) -> Engine {
    let (engine, _rx) = Engine::new(cfg.clone(), state, state_dir.to_path_buf());
    engine
}

#[test]
fn rename_workspace_persists_and_model_label_updates() {
    let sb = sandbox("ws-rename");
    seed_state(&sb.state);
    rename_workspace(&sb.state, "w1", "renamed-alpha").unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.workspaces[0].name, "renamed-alpha");
    assert_eq!(saved.workspaces[0].path, "/tmp/ordust-scratch/alpha");

    let mut view = GuiState::with_model(saved, &sb.state, "fake-model", 60_000);
    let label = view.rows.iter().find_map(|r| match r {
        TreeRow::Workspace { workspace, .. } if workspace.id == "w1" => Some(format_tree_row(r, 0)),
        _ => None,
    }).unwrap();
    assert!(label.contains("renamed-alpha"), "{}", label);

    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(0)), Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(0)), Action::Redraw);
    assert_eq!(view.handle_key(key("m")), Action::Redraw);
    assert_eq!(view.input, "renamed-alpha");
    assert!(view.in_input());
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert_eq!(view.focus, Focus::Sidebar);
}

#[test]
fn remove_workspace_cancels_running_agents_and_persists() {
    let server = FakeServer::start(vec![Reply::Delay(std::time::Duration::from_secs(30), sse_response(&[]))]);
    let sb = sandbox("ws-remove");
    let mut cfg = config(&server.url, 60_000);
    cfg.worktree_root = sb.root.join("worktrees");
    let state = seed_state(&sb.state);
    let engine = engine_for(&cfg, state, &sb.state);
    engine.submit("a1", "long running").unwrap();
    let deadline = common::Instant::now() + common::Duration::from_secs(5);
    while !engine.is_active("a1") && common::Instant::now() < deadline {
        std::thread::sleep(common::Duration::from_millis(10));
    }
    assert!(engine.is_active("a1"));

    remove_workspace(&engine, "w1").unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.workspaces.len(), 1);
    assert_eq!(saved.workspaces[0].id, "w2");
    assert_eq!(saved.agents.len(), 1);
    assert_eq!(saved.agents[0].id, "b1");
    assert!(!engine.is_active("a1"));
}

#[test]
fn worktree_workspace_creates_branch_and_reports_bad_inputs() {
    let sb = sandbox("ws-worktree");
    let repo = sb.root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.name", "test"]).current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.email", "test@example.com"]).current_dir(&repo).status().unwrap().success());
    fs::write(repo.join("README.md"), "hello\n").unwrap();
    assert!(Command::new("git").args(["add", "."]).current_dir(&repo).status().unwrap().success());
    assert!(Command::new("git").args(["commit", "-qm", "init"]).current_dir(&repo).status().unwrap().success());

    let mut cfg = config("http://127.0.0.1:1", 60_000);
    cfg.worktree_root = sb.root.join("worktrees");
    let agent = create_worktree_workspace(&sb.state, &cfg, repo.to_str().unwrap(), "feature-x").unwrap();
    let wt = cfg.worktree_root.join("feature-x");
    assert!(wt.join("README.md").exists());
    let branch = Command::new("git").args(["-C", wt.to_str().unwrap(), "rev-parse", "--abbrev-ref", "HEAD"])
        .output().unwrap();
    assert_eq!(String::from_utf8_lossy(&branch.stdout).trim(), "feature-x");
    assert_eq!(agent.status, "idle");
    assert_eq!(agent.cwd, wt.to_string_lossy());
    let saved = load_state(&sb.state).unwrap();
    assert!(saved.workspaces.iter().any(|w| w.path == wt.to_string_lossy()));
    assert!(saved.agents.iter().any(|a| a.id == agent.id && a.workspace == agent.workspace));

    assert!(create_worktree_workspace(&sb.state, &cfg, sb.root.to_str().unwrap(), "bad-repo").is_err());
    assert!(create_worktree_workspace(&sb.state, &cfg, repo.to_str().unwrap(), "feature-x").is_err());
    let after = load_state(&sb.state).unwrap();
    assert_eq!(after.workspaces.len(), saved.workspaces.len());
    assert_eq!(after.agents.len(), saved.agents.len());
}

#[test]
fn folder_picker_path_matches_typed_workspace_and_creates_root_agent() {
    let sb = sandbox("ws-picker");
    let state = seed_state(&sb.state);
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", 60_000);
    let picked = sb.root.join("picked-folder");
    assert_eq!(view.pick_workspace_path(picked.clone()), Some(InputAction::NewWorkspace { path: picked.clone() }));

    view.start_new_workspace(&sb.state);
    view.input = picked.display().to_string();
    assert_eq!(view.handle_key(key("enter")), Action::NewWorkspace { path: picked.clone() });

    let cfg = config("http://127.0.0.1:1", 60_000);
    let engine = engine_for(&cfg, state, &sb.state);
    let agent = engine.add_workspace(&picked).unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert!(picked.is_dir());
    assert!(saved.workspaces.iter().any(|w| w.path == picked.to_string_lossy()));
    assert_eq!(saved.agents.iter().filter(|a| a.id == agent.id).count(), 1);
    assert_eq!(agent.parent_id, None);
    assert_eq!(agent.status, "idle");
}

#[test]
fn editor_launch_uses_configured_command_and_reports_failure() {
    let sb = sandbox("ws-editor");
    let marker = sb.root.join("editor-marker.txt");
    let script = sb.root.join("fake-editor.sh");
    fs::write(&script, format!("#!/bin/sh\nprintf '%s' \"$1\" > \"{}\"\n", marker.display())).unwrap();
    Command::new("chmod").args(["+x", script.to_str().unwrap()]).status().unwrap();

    let mut cfg = config("http://127.0.0.1:1", 60_000);
    cfg.worktree_root = sb.root.join("worktrees");
    cfg.editor_cmd = Some(script.to_string_lossy().into_owned());
    let path = sb.root.join("some-workspace");
    fs::create_dir_all(&path).unwrap();
    open_workspace_editor(&cfg, path.to_str().unwrap()).unwrap();
    let deadline = common::Instant::now() + common::Duration::from_secs(5);
    let mut content = String::new();
    while content.is_empty() && common::Instant::now() < deadline {
        content = fs::read_to_string(&marker).unwrap_or_default();
        if content.is_empty() {
            std::thread::sleep(common::Duration::from_millis(10));
        }
    }
    assert_eq!(content, path.to_string_lossy());

    cfg.editor_cmd = Some(sb.root.join("no-such-editor").to_string_lossy().into_owned());
    assert!(open_workspace_editor(&cfg, path.to_str().unwrap()).is_err());
}

#[test]
fn gui_key_mapping_for_workspace_actions_and_confirm_states() {
    let sb = sandbox("ws-keys");
    let state = seed_state(&sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);

    assert_eq!(view.click_target(ClickTarget::NewWorkspaceButton), Action::PickFolder);
    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(0)), Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(0)), Action::Redraw);

    assert_eq!(view.handle_key(key("m")), Action::Redraw);
    assert_eq!(view.input, "alpha");
    assert!(view.prompt_ws_rename.is_some());
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(view.prompt_ws_rename.is_none());

    assert_eq!(view.handle_key(key("m")), Action::Redraw);
    type_text(&mut view, "");
    assert_eq!(view.handle_key(key("enter")), Action::RenameWorkspace { workspace_id: "w1".into(), name: "alpha".into() });

    assert_eq!(view.handle_key(shifted("X")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert!(view.confirm_workspace_remove.is_none());
    assert_eq!(view.handle_key(shifted("X")), Action::Redraw);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(view.confirm_workspace_remove.is_none());
    assert_eq!(view.handle_key(shifted("X")), Action::Redraw);
    assert_eq!(view.handle_key(key("y")), Action::RemoveWorkspace { workspace_id: "w1".into() });

    assert_eq!(view.handle_key(key("o")), Action::OpenEditor { workspace_id: "w1".into() });
    assert_eq!(view.handle_key(key("g")), Action::Redraw);
    assert!(view.prompt_worktree);
    type_text(&mut view, "/repo feature");
    assert_eq!(view.handle_key(key("enter")), Action::WorktreeWorkspace {
        repo: "/repo".into(), branch: "feature".into(),
    });
    assert!(!view.prompt_worktree);

    let mut env = HashMap::new();
    env.insert("HOME".into(), sb.root.to_string_lossy().into_owned());
    env.insert("OPENAI_API_KEY".into(), "k".into());
    env.insert("ORDUST_MODEL".into(), "m".into());
    let cfg_path = sb.root.join("config.json");
    fs::write(&cfg_path, r#"{"worktree_root":"~/my-worktrees","editor_cmd":"zed"}"#).unwrap();
    env.insert("ORDUST_CONFIG".into(), cfg_path.to_string_lossy().into_owned());
    let resolved = ordust::config::resolve(ordust::config::CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.worktree_root, sb.root.join("my-worktrees"));
    assert_eq!(resolved.config.editor_cmd.as_deref(), Some("zed"));
}
