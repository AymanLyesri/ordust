use crate::common;

#[path = "agent_tree/parentwake.rs"]
mod parentwake;

use common::{config, sandbox, state_with, text_frame, FakeServer, Reply, Sandbox};
use ordust::gui::model::{
    format_queue_detail, hit_test, notification_target, window_title, Action, ClickTarget, Focus,
    GuiState, KeyInput, LayoutGeometry, NotificationTracker, CARD_MARGIN,
};
use ordust::{Engine, MAX_CHILDREN, MAX_DEPTH};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

fn engine(url: &str, sb: &Sandbox) -> (Engine, Receiver<(String, ordust::EngineEvent)>) {
    let state = state_with(&sb.root, &sb.state);
    Engine::new(config(url, 20000), state, sb.state.clone())
}

fn wait_active(engine: &Engine, id: &str, want: bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.is_active(id) != want && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(engine.is_active(id), want, "active state for {}", id);
}

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn geometry(sidebar_width: f32, rows: usize) -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width,
        header_height: 44.0,
        row_height: 30.0,
        arrow_width: 26.0,
        row_count: rows,
        input_top: 650.0,
        footer_top: 694.0,
    }
}

#[test]
fn spawn_child_creates_child_in_same_workspace_and_respects_limits() {
    let sb = sandbox("b6-spawn-child");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("child ok", Some("stop"))])]);
    let (eng, _rx) = engine(&srv.url, &sb);
    let child = eng.spawn_child("a1", "worker-one", Some("do work")).unwrap();
    assert_eq!(child.parent_id.as_deref(), Some("a1"));
    assert_eq!(child.workspace, "w1");
    assert_eq!(child.cwd, sb.root.display().to_string());
    wait_active(&eng, &child.id, true);
    wait_active(&eng, &child.id, false);
    let state = eng.rt.state.lock().unwrap();
    assert!(state.agents.iter().any(|a| a.id == child.id));
    assert!(std::path::Path::new(&child.session_file).exists() || sb.state.join("sessions").join(format!("{}.jsonl", child.id)).exists());
    drop(state);

    for i in 0..MAX_CHILDREN - 1 {
        eng.spawn_child("a1", &format!("extra-{}", i), None).unwrap();
    }
    let err = eng.spawn_child("a1", "too-many", None).unwrap_err();
    assert!(err.contains("max children"), "{}", err);

    let mut parent = child.id;
    for _ in 0..MAX_DEPTH - 1 {
        let next = eng.spawn_child(&parent, "deep", None).unwrap();
        parent = next.id;
    }
    let err = eng.spawn_child(&parent, "too-deep", None).unwrap_err();
    assert!(err.contains("max depth"), "{}", err);
    eng.cancel_all();
}

#[test]
fn cancel_subtree_cancels_selected_and_descendants_only() {
    let sb = sandbox("b6-cancel-subtree");
    let srv = FakeServer::start(vec![
        Reply::sse(&[text_frame("root", Some("stop"))]),
        Reply::sse(&[text_frame("child", Some("stop"))]),
        Reply::sse(&[text_frame("other", Some("stop"))]),
    ]);
    let (eng, _rx) = engine(&srv.url, &sb);
    let c1 = eng.spawn_child("a1", "child", None).unwrap();
    let c2 = eng.spawn_child(&c1.id, "grandchild", None).unwrap();
    eng.submit("a1", "root prompt").unwrap();
    eng.submit(&c1.id, "child prompt").unwrap();
    eng.submit(&c2.id, "grand prompt").unwrap();
    wait_active(&eng, "a1", true);
    wait_active(&eng, &c1.id, true);
    wait_active(&eng, &c2.id, true);
    let cancelled = eng.cancel_subtree("a1").unwrap();
    assert_eq!(cancelled, 3);
    wait_active(&eng, "a1", false);
    wait_active(&eng, &c1.id, false);
    wait_active(&eng, &c2.id, false);
    eng.cancel_all();
}

#[test]
fn queued_prompts_lists_pending_text_per_agent() {
    let sb = sandbox("b6-queue");
    let srv = FakeServer::start(vec![
        common::Reply::Delay(Duration::from_millis(400), common::http_response("200 OK", &common::sse_response(&[text_frame("first", Some("stop"))]))),
    ]);
    let (eng, _rx) = engine(&srv.url, &sb);
    eng.submit("a1", "first").unwrap();
    wait_active(&eng, "a1", true);
    eng.submit("a1", "second").unwrap();
    eng.submit("a1", "third").unwrap();
    assert_eq!(eng.queued_counts().get("a1"), Some(&2));
    assert_eq!(eng.queued_prompts().get("a1"), Some(&vec!["second".to_string(), "third".to_string()]));
    eng.cancel_all();
}

#[test]
fn window_title_reports_live_workspace_agent_and_status_counts() {
    let sb = sandbox("b6-title");
    let mut state = state_with(&sb.root, &sb.state);
    assert_eq!(window_title(&state), "ordust · 1 workspaces · 1 agents · 0 working · 0 blocked · 0 error");
    let mut c = common::agent("a2", "worker", &sb.root, &sb.state);
    c.parent_id = Some("a1".into());
    c.status = "working".into();
    let mut b = common::agent("a3", "planner", &sb.root, &sb.state);
    b.status = "blocked".into();
    let mut e = common::agent("a4", "reviewer", &sb.root, &sb.state);
    e.status = "error".into();
    state.agents.extend([c, b, e]);
    state.workspaces.push(ordust::Workspace {
        id: "w2".into(), name: "other".into(), path: sb.root.display().to_string(),
        system_prompt: None, acceptance_cmd: None, verify: None,
    });
    assert_eq!(window_title(&state), "ordust · 2 workspaces · 4 agents · 1 working · 1 blocked · 1 error");
}

#[test]
fn queue_detail_and_gui_sync_show_pending_prompts() {
    assert_eq!(format_queue_detail(&[]), None);
    assert_eq!(format_queue_detail(&["first prompt".into()]), Some("queue (1): 1) first prompt".into()));
    assert_eq!(
        format_queue_detail(&["first prompt".into(), "second".into()]),
        Some("queue (2): 1) first prompt | 2) second".into()),
    );
    let sb = sandbox("b6-queue-detail");
    let state = state_with(&sb.root, &sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 20000);
    view.sync_queued_prompts(std::collections::HashMap::from([(
        "a1".into(), vec!["first prompt".into(), "second".into()],
    )]));
    assert_eq!(view.queue_detail().as_deref(), Some("queue (2): 1) first prompt | 2) second"));
    let child = ordust::Agent { id: "a2".into(), name: "child".into(), parent_id: Some("a1".into()), ..common::agent("a2", "child", &sb.root, &sb.state) };
    view.state.agents.push(child);
    view.rebuild_rows();
    assert!(view.select_agent("a2"));
    assert_eq!(view.queue_detail(), None);
}

#[test]
fn notification_target_resolves_agent_from_notification() {
    let sb = sandbox("b6-notify-focus");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "blocked".into();
    state.agents[0].pending_question = Some("Which branch?".into());
    let mut prev = state.clone();
    prev.agents[0].status = "idle".into();
    let mut tracker = NotificationTracker::default();
    let notes = tracker.decide(&prev, &state);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].body.contains("root") && notes[0].body.contains("proj"));
    assert_eq!(notification_target(&notes[0], &state).as_deref(), Some("a1"));
    assert_eq!(notification_target(&ordust::gui::model::Notification { title: "ordust".into(), body: "unknown".into() }, &state), None);
}

#[test]
fn gui_spawn_child_and_stop_subtree_are_reachable_by_key_and_button() {
    let sb = sandbox("b6-gui-actions");
    let mut state = state_with(&sb.root, &sb.state);
    let mut child = common::agent("a2", "worker-one", &sb.root, &sb.state);
    child.parent_id = Some("a1".into());
    state.agents.push(child);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 20000);
    let g = geometry(300.0, view.rows.len());
    assert_eq!(hit_test(340.0, CARD_MARGIN + 10.0, &g, &view.rows), ClickTarget::Content);
    assert_eq!(hit_test(500.0, CARD_MARGIN + 10.0, &g, &view.rows), ClickTarget::Content);
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert_eq!(view.focus, Focus::Input);
    assert!(view.prompt_spawn_child.is_some());
    assert_eq!(view.handle_key(key("enter")), Action::SpawnChild { parent_id: "a1".into(), name: "child".into() });
    view.cancel_input();
    assert_eq!(view.handle_key(key("S")), Action::CancelSubtree { agent_id: "a1".into() });
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert!(view.prompt_spawn_child.is_some());
}

#[test]
fn merge_external_state_adds_external_workers_and_protects_active_agents() {
    use std::collections::HashSet;

    let sb = sandbox("merge-external-add");
    let mut local = state_with(&sb.root, &sb.state);
    local.ui.theme = "light".into();
    local.agents[0].status = "working".into();
    local.agents[0].token_ratio = 1.5;
    let mut disk = local.clone();
    disk.ui.theme = "dark".into();
    disk.agents[0].status = "idle".into();
    disk.agents[0].token_ratio = 1.0;
    let mut worker = common::agent("a99", "worker-ext", &sb.root, &sb.state);
    worker.parent_id = None;
    worker.profile = "worker".into();
    worker.status = "working".into();
    disk.agents.push(worker);
    disk.workspaces.push(ordust::Workspace {
        id: "w2".into(), name: "other".into(), path: sb.root.display().to_string(),
        system_prompt: None, acceptance_cmd: None, verify: None,
    });
    let active = HashSet::from(["a1".to_string()]);
    assert!(ordust::state::merge_external_state(&mut local, &disk, &active));
    assert_eq!(local.ui.theme, "light");
    let root = local.agents.iter().find(|a| a.id == "a1").unwrap();
    assert_eq!(root.status, "working");
    assert_eq!(root.token_ratio, 1.5);
    assert!(local.agents.iter().any(|a| a.id == "a99" && a.profile == "worker"));
    assert!(local.workspaces.iter().any(|w| w.id == "w2"));
    assert!(!ordust::state::merge_external_state(&mut local, &disk, &active));
}

#[test]
fn external_worker_transcript_reloads_and_status_updates_apply() {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::PathBuf;

    let dir = PathBuf::from(format!("/tmp/ordust-ordo-link-ext-sync-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sessions")).unwrap();
    let mut state = state_with(&dir, &dir);
    let mut worker = common::agent("a99", "worker-smoke", &dir, &dir);
    worker.parent_id = Some("a1".into());
    worker.profile = "worker".into();
    worker.status = "working".into();
    state.agents.push(worker.clone());
    let history = vec![common::msg("user", Some("brief for worker"))];
    fs::write(&worker.session_file, serde_json::to_string(&history).unwrap() + "\n").unwrap();
    let mut stamps = HashMap::new();
    let active = HashSet::new();
    let changes = ordust::gui::external_session_changes(&state, &active, &mut stamps);
    assert!(changes.contains(&"a99".to_string()), "{:?}", changes);
    assert!(ordust::gui::external_session_changes(&state, &active, &mut stamps).is_empty());
    let mut view = GuiState::with_model(state.clone(), &dir, "fake-model", 20000);
    view.reload_transcript("a99");
    assert!(view.transcripts[&"a99".to_string()].iter().any(|l| l.text.contains("brief for worker")));
    fs::write(&worker.session_file, serde_json::to_string(&[
        common::msg("user", Some("brief for worker")),
        common::msg("assistant", Some("working on it")),
    ]).unwrap() + "\n").unwrap();
    let changes = ordust::gui::external_session_changes(&state, &active, &mut stamps);
    assert_eq!(changes, vec!["a99".to_string()]);
    view.reload_transcript("a99");
    assert!(view.transcripts[&"a99".to_string()].iter().any(|l| l.text.contains("working on it")));
    let mut disk = state.clone();
    disk.agents.iter_mut().find(|a| a.id == "a99").unwrap().status = "done".into();
    assert!(ordust::state::merge_external_state(&mut state, &disk, &active));
    assert_eq!(state.agents.iter().find(|a| a.id == "a99").unwrap().status, "done");
    assert!(!ordust::state::merge_external_state(&mut state, &disk, &active));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn merge_external_state_updates_idle_agents_and_workspaces_and_keeps_local_active_agents() {
    use std::collections::HashSet;

    let sb = sandbox("merge-external-update");
    let mut local = state_with(&sb.root, &sb.state);
    let mut local_active = common::agent("a7", "local-active", &sb.root, &sb.state);
    local_active.status = "working".into();
    local.agents.push(local_active);
    let mut disk = local.clone();
    disk.agents.retain(|a| a.id != "a7");
    disk.agents[0].status = "done".into();
    disk.agents[0].prompt_tokens = 42;
    disk.workspaces[0].name = "renamed-by-worker".into();
    let active = HashSet::from(["a7".to_string()]);
    assert!(ordust::state::merge_external_state(&mut local, &disk, &active));
    assert_eq!(local.workspaces[0].name, "renamed-by-worker");
    let root = local.agents.iter().find(|a| a.id == "a1").unwrap();
    assert_eq!(root.status, "done");
    assert_eq!(root.prompt_tokens, 42);
    assert!(local.agents.iter().any(|a| a.id == "a7" && a.status == "working"));
    assert!(!ordust::state::merge_external_state(&mut local, &disk, &active));
    let inactive = HashSet::new();
    assert!(ordust::state::merge_external_state(&mut local, &disk, &inactive));
    assert!(!local.agents.iter().any(|a| a.id == "a7"));
    assert!(!ordust::state::merge_external_state(&mut local, &disk, &inactive));
}

#[test]
fn headless_run_preserves_fresher_disk_state_for_non_owned_agents() {
    use common::{http_response, sse_response};
    use std::fs;

    let sb = sandbox("headless-merge");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let srv = FakeServer::start(vec![Reply::Delay(
        Duration::from_millis(400),
        http_response("200 OK", &sse_response(&[text_frame("WORKER_OK", Some("stop"))])),
    )]);
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "working".into();
    state.ui.theme = "light".into();
    ordust::save_state(&sb.state, &state).unwrap();
    let info = serde_json::json!({
        "pid": std::process::id(), "exe": "ordust", "args": [],
        "socket": "control.sock", "started": 0u64,
    });
    fs::write(sb.state.join("instance.json"), info.to_string()).unwrap();
    let writer = std::thread::spawn({
        let dir = sb.state.clone();
        let root = sb.root.clone();
        move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if ordust::load_state(&dir).ok().is_some_and(|s| s.agents.iter().any(|a| a.name == "worker-one")) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut disk = state_with(&root, &dir);
            disk.agents[0].status = "done".into();
            let mut peer = common::agent("a99", "peer", &root, &dir);
            peer.status = "working".into();
            disk.agents.push(peer);
            disk.ui.theme = "dark".into();
            disk.workspaces.push(ordust::Workspace {
                id: "w2".into(), name: "other".into(), path: root.display().to_string(),
                system_prompt: None, acceptance_cmd: None, verify: None,
            });
            ordust::save_state(&dir, &disk).unwrap();
        }
    });
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&srv.url, 20000), "do task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    writer.join().unwrap();
    let disk = ordust::load_state(&sb.state).unwrap();
    assert_eq!(disk.agents.iter().find(|a| a.id == "a1").unwrap().status, "done");
    assert_eq!(disk.ui.theme, "dark");
    assert!(disk.agents.iter().any(|a| a.id == "a99" && a.status == "working"));
    assert!(disk.workspaces.iter().any(|w| w.id == "w2"));
    assert_eq!(disk.agents.iter().find(|a| a.name == "worker-one").unwrap().status, "done");
}

#[test]
fn headless_in_process_child_is_owned_and_merges_with_fresher_disk_state() {
    use common::{http_response, sse_response, tool_frame};
    use std::fs;

    let sb = sandbox("headless-child-merge");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let args = serde_json::json!({"name": "worker-child", "prompt": "child task"}).to_string();
    let srv = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(300), http_response("200 OK",
            &sse_response(&[tool_frame(0, Some("c1"), Some("spawn_agent"), Some(&args), Some("tool_calls"))]))),
        Reply::sse(&[text_frame("CHILD_OK", Some("stop"))]),
        Reply::sse(&[text_frame("PARENT_OK", Some("stop"))]),
    ]);
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "working".into();
    state.ui.theme = "light".into();
    ordust::save_state(&sb.state, &state).unwrap();
    let info = serde_json::json!({
        "pid": std::process::id(), "exe": "ordust", "args": [],
        "socket": "control.sock", "started": 0u64,
    });
    fs::write(sb.state.join("instance.json"), info.to_string()).unwrap();
    let writer = std::thread::spawn({
        let dir = sb.state.clone();
        let root = sb.root.clone();
        move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if ordust::load_state(&dir).ok().is_some_and(|s| s.agents.iter().any(|a| a.name == "worker-one")) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut disk = state_with(&root, &dir);
            disk.agents[0].status = "done".into();
            disk.ui.theme = "dark".into();
            ordust::save_state(&dir, &disk).unwrap();
        }
    });
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&srv.url, 20000), "do task", "worker-one", &sb.state,
        Some("a1"), None, &mut out, &mut err).unwrap();
    writer.join().unwrap();
    let disk = ordust::load_state(&sb.state).unwrap();
    let root = disk.agents.iter().find(|a| a.name == "worker-one").unwrap();
    let child = disk.agents.iter().find(|a| a.name == "worker-child").unwrap();
    assert_eq!(child.parent_id.as_deref(), Some(root.id.as_str()));
    assert_eq!(child.status, "done");
    assert_eq!(root.status, "done");
    assert_eq!(disk.agents.iter().find(|a| a.id == "a1").unwrap().status, "done");
    assert_eq!(disk.ui.theme, "dark");
}
