use crate::common;
use common::*;
use ordust::gui::model::{Action, ClickTarget, Focus, GuiState, KeyInput};
use ordust::{load_state, save_state, SessionInfo, State};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

const CAP: usize = 60_000;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn shifted(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: true }
}

fn drain(rx: &Receiver<(String, EngineEvent)>) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Ok((_, ev)) = rx.try_recv() {
        events.push(ev);
    }
    events
}

fn two_agent_state(root: &PathBuf, state_dir: &PathBuf) -> State {
    let mut state = state_with(root, state_dir);
    state.workspaces.push(ordust::Workspace {
        id: "w2".into(), name: "other".into(), path: root.join("other").display().to_string(),
        system_prompt: None, acceptance_cmd: None, verify: None,
    });
    let mut b = state.agents[0].clone();
    b.id = "b1".into();
    b.name = "worker".into();
    b.workspace = "w2".into();
    b.cwd = root.join("other").display().to_string();
    state.agents.push(b);
    state
}

#[test]
fn gui_prefs_persist_collapsed_selected_and_sidebar_scroll() {
    let sb = sandbox("ws-prefs");
    let state = two_agent_state(&sb.root, &sb.state);
    save_state(&sb.state, &state).unwrap();
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    assert!(view.select_agent("b1"));
    view.toggle_collapse("w1");
    view.set_sidebar_scroll(140.0);
    save_state(&sb.state, &view.state).unwrap();

    let loaded = load_state(&sb.state).unwrap();
    assert_eq!(loaded.ui.collapsed, vec!["w1".to_string()]);
    assert_eq!(loaded.ui.selected_agent.as_deref(), Some("b1"));
    assert_eq!(loaded.ui.sidebar_scroll, 140.0);

    let restored = GuiState::with_model(loaded, &sb.state, "fake-model", CAP);
    assert!(restored.collapsed.contains("w1"));
    assert_eq!(restored.selected_agent().map(|a| a.id.as_str()), Some("b1"));
    assert_eq!(restored.sidebar_scroll, 140.0);
    assert!(restored.rows.iter().all(|r| !matches!(r, ordust::gui::model::TreeRow::Agent { agent, .. } if agent.id == "a1")));

    let mut moved = GuiState::with_model(restored.state.clone(), &sb.state, "fake-model", CAP);
    moved.expand_workspace("w1");
    let _ = moved.move_selection(1);
    let selected_id = moved.selected_agent().map(|a| a.id.clone());
    assert_eq!(moved.state.ui.selected_agent, selected_id);
    assert!(moved.state.ui.collapsed.is_empty());
}

#[test]
fn sessions_overlay_search_and_actions_plus_engine_delete_rename_export() {
    let sb = sandbox("session-polish");
    let server = FakeServer::start(vec![]);
    let state = state_with(&sb.root, &sb.state);
    save_state(&sb.state, &state).unwrap();
    let dir = sb.state.join("sessions");
    fs::create_dir_all(&dir).unwrap();
    let current = dir.join("a1.jsonl");
    let old = dir.join("a1-1.jsonl");
    let extra = dir.join("a1-2.jsonl");
    fs::write(&current, format!("{}\n", serde_json::to_string(&vec![msg("user", Some("current hello"))]).unwrap())).unwrap();
    fs::write(&old, format!("{}\n", serde_json::to_string(&vec![msg("user", Some("old stuff"))]).unwrap())).unwrap();
    fs::write(&extra, format!("{}\n", serde_json::to_string(&vec![msg("user", Some("archive hello"))]).unwrap())).unwrap();
    let (engine, rx) = Engine::new(config(&server.url, CAP), state, sb.state.clone());

    let list = engine.list_sessions("a1").unwrap();
    assert_eq!(list.len(), 3);
    assert!(engine.delete_session("a1", &current.display().to_string()).is_err());
    engine.delete_session("a1", &old.display().to_string()).unwrap();
    assert!(!old.exists());
    assert_eq!(engine.list_sessions("a1").unwrap().len(), 2);
    assert!(drain(&rx).iter().any(|e| matches!(e, EngineEvent::Notice(n) if n.contains("deleted session"))));

    let renamed = engine.rename_session("a1", &extra.display().to_string(), "renamed-session").unwrap();
    assert_eq!(renamed, "a1-renamed-session.jsonl");
    assert!(dir.join("a1-renamed-session.jsonl").exists());
    assert!(engine.rename_session("a1", &dir.join("a1-renamed-session.jsonl").display().to_string(), "a1").is_err());
    let exported = engine.export_session("a1", &dir.join("a1-renamed-session.jsonl").display().to_string()).unwrap();
    let content = fs::read_to_string(&exported).unwrap();
    assert!(content.contains("archive hello"));
    assert!(exported.file_name().unwrap().to_string_lossy().starts_with("a1-renamed-session-"));

    engine.rename_session("a1", &current.display().to_string(), "current-renamed").unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].session_file, dir.join("a1-current-renamed.jsonl").display().to_string());
    assert!(engine.export_session("a1", "missing.jsonl").is_err());

    let mut view = GuiState::with_model(state_with(&sb.root, &sb.state), &sb.state, "fake-model", CAP);
    let sessions = vec![
        SessionInfo { file: current.display().to_string(), name: "a1.jsonl".into(), messages: 2, preview: "current hello".into() },
        SessionInfo { file: old.display().to_string(), name: "a1-1.jsonl".into(), messages: 1, preview: "old stuff".into() },
    ];
    assert!(view.open_history(sessions));
    assert_eq!(view.handle_key(key("/")), Action::Redraw);
    assert!(view.history_search);
    for c in "old".chars() {
        view.handle_key(key(&c.to_string()));
    }
    assert_eq!(view.history_query, "old");
    assert_eq!(view.history_visible().len(), 1);
    assert_eq!(view.history_selected_file().as_deref(), Some(old.to_str().unwrap()));
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.history_search);
    assert!(view.history_query.is_empty());
    assert_eq!(view.history_visible().len(), 2);

    assert!(matches!(view.handle_key(key("d")), Action::DeleteSession { .. }));
    assert_eq!(view.handle_key(key("r")), Action::Redraw);
    assert!(view.history_rename.is_some());
    assert_eq!(view.input, "a1");
    view.handle_key(key("x"));
    assert_eq!(view.input, "a1x");
    assert_eq!(view.handle_key(key("enter")), Action::RenameSession {
        agent_id: "a1".into(), file: current.display().to_string(), name: "a1x".into(),
    });
    assert!(view.history_rename.is_none());
    assert!(matches!(view.handle_key(key("e")), Action::ExportSession { .. }));
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.history_open);
}

#[test]
fn workspace_remove_confirms_active_subtree_and_accepts_dropped_folders() {
    let sb = sandbox("ws-active-confirm");
    let mut state = two_agent_state(&sb.root, &sb.state);
    state.agents[0].status = "working".into();
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);
    assert_eq!(view.selected_agent().map(|a| a.id.as_str()), Some("a1"));
    let ws_row = view.rows.iter().position(|r| matches!(r, ordust::gui::model::TreeRow::Workspace { workspace, .. } if workspace.id == "w1")).unwrap();
    assert_eq!(view.click_target(ClickTarget::WorkspaceAddAgentButton(ws_row)),
        Action::AddAgent { workspace_id: "w1".into() });
    assert_eq!(view.start_workspace_remove_for("w1"), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert!(view.workspace_remove_prompt().unwrap().contains("1 active"));
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert!(view.confirm_workspace_remove.is_none());
    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(ws_row)), Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::ToggleCollapse(ws_row)), Action::Redraw);
    let ws_row = view.rows.iter().position(|r| matches!(r, ordust::gui::model::TreeRow::Workspace { workspace, .. } if workspace.id == "w1")).unwrap();
    view.selected = ws_row;
    assert_eq!(view.handle_key(shifted("X")), Action::Redraw);
    assert!(view.workspace_remove_prompt().unwrap().contains("active agent"));
    assert_eq!(view.handle_key(key("y")), Action::RemoveWorkspace { workspace_id: "w1".into() });

    let folder = sb.root.join("drop-dir");
    fs::create_dir_all(&folder).unwrap();
    let file = sb.root.join("drop-file.txt");
    fs::write(&file, "x").unwrap();
    assert_eq!(view.drop_paths(&[file.clone()]), Vec::<Action>::new());
    assert!(view.status_line.contains("drop a folder"));
    assert_eq!(view.drop_paths(&[folder.clone(), file]), vec![Action::NewWorkspace { path: folder }]);
    view.focus = Focus::Sidebar;
}
