use crate::engine::{agent, config, sandbox, sse_response, text_frame, FakeServer};
use std::os::unix::fs::PermissionsExt;
use ordust::{load_state, Message};
use std::fs;
use std::path::PathBuf;

#[test]
fn run_root_with_parent_reuses_agent_record_and_continues_its_session() {
    let sb = sandbox("reuse-successive-runs");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![
        sse_response(&[text_frame("FIRST", Some("stop"))]),
        sse_response(&[text_frame("SECOND", Some("stop"))]),
    ], false);
    let state = crate::engine::state_for(&sb);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "first task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let first = load_state(&sb.state).unwrap();
    let first_agent = first.agents.iter().find(|a| a.name == "worker-one").unwrap().clone();
    assert_eq!(first_agent.status, "done");
    assert_eq!(first_agent.parent_id.as_deref(), Some("a1"));
    assert_eq!(first_agent.profile, "worker");
    let session = PathBuf::from(&first_agent.session_file);
    let first_len = fs::metadata(&session).unwrap().len();
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "second task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out2, &mut err2).unwrap();
    let second = load_state(&sb.state).unwrap();
    let matches: Vec<_> = second.agents.iter().filter(|a| a.name == "worker-one").collect();
    assert_eq!(matches.len(), 1, "expected one agent for the family, got {:?}", matches);
    assert_eq!(matches[0].id, first_agent.id);
    assert_eq!(matches[0].session_file, first_agent.session_file);
    assert_eq!(matches[0].status, "done");
    assert_eq!(matches[0].profile, "worker");
    assert!(fs::metadata(&session).unwrap().len() > first_len);
    let snapshots: Vec<_> = fs::read_to_string(&session).unwrap().lines()
        .filter_map(|l| serde_json::from_str::<Vec<Message>>(l).ok())
        .collect();
    assert!(snapshots.len() >= 2);
    assert!(snapshots.iter().any(|s| s.iter().any(|m| m.content.as_deref() == Some("first task")
        || m.content.as_deref() == Some("FIRST"))));
    assert!(snapshots.iter().any(|s| s.iter().any(|m| m.content.as_deref() == Some("second task")
        || m.content.as_deref() == Some("SECOND"))));
    let session_files: Vec<_> = fs::read_dir(sb.state.join("sessions")).unwrap()
        .map(|e| e.unwrap().file_name()).collect();
    assert_eq!(session_files.len(), 1, "unexpected session files: {:?}", session_files);
}

#[test]
fn run_root_with_parent_creates_separate_record_for_different_name() {
    let sb = sandbox("reuse-different-name");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![
        sse_response(&[text_frame("ONE", Some("stop"))]),
        sse_response(&[text_frame("TWO", Some("stop"))]),
    ], false);
    ordust::save_state(&sb.state, &crate::engine::state_for(&sb)).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "task one", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    ordust::engine::run_root_with_parent(&config(&server.url), "task two", "worker-two", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents.iter().filter(|a| a.name == "worker-one").count(), 1);
    assert_eq!(saved.agents.iter().filter(|a| a.name == "worker-two").count(), 1);
    assert_ne!(
        saved.agents.iter().find(|a| a.name == "worker-one").unwrap().id,
        saved.agents.iter().find(|a| a.name == "worker-two").unwrap().id
    );
}

#[test]
fn run_root_with_parent_reuses_working_agent_with_wrong_cmdline_pid() {
    let sb = sandbox("reuse-wrong-cmdline");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("NEW", Some("stop"))])], false);
    let mut state = crate::engine::state_for(&sb);
    let stale_id = format!("a{}-1", std::process::id());
    let mut stale = agent(&stale_id, "worker-one", Some("a1"), "w1", &sb.root, &sb.state, "working");
    stale.created = 2;
    stale.prompt_tokens = 7;
    state.agents.push(stale);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    let matches: Vec<_> = saved.agents.iter().filter(|a| a.name == "worker-one").collect();
    assert_eq!(matches.len(), 1, "alive pid with wrong cmdline must be reused");
    assert_eq!(matches[0].id, stale_id);
    assert_eq!(matches[0].status, "done");
}

#[test]
fn run_root_with_parent_does_not_reuse_active_working_agent() {
    let sb = sandbox("reuse-active-working");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("NEW", Some("stop"))])], false);
    let script = sb.root.join("fake-agent.sh");
    fs::write(&script, "#!/bin/bash\nkill -STOP $$\n").unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    let active_id = format!("a{}-1", std::process::id());
    let mut child = std::process::Command::new(&script)
        .args(["run", "--name=worker-one", &format!("--agent-id={}", active_id),
            "--state-dir", &sb.state.display().to_string()])
        .spawn().unwrap();
    let mut state = crate::engine::state_for(&sb);
    let mut active = agent(&active_id, "worker-one", Some("a1"), "w1", &sb.root, &sb.state, "working");
    active.pid = Some(child.id());
    active.created = 2;
    active.prompt_tokens = 7;
    state.agents.push(active);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let _ = child.kill();
    let _ = child.wait();
    let saved = load_state(&sb.state).unwrap();
    let matches: Vec<_> = saved.agents.iter().filter(|a| a.name == "worker-one").collect();
    assert_eq!(matches.len(), 2, "active matching run must not be reused");
    let original = saved.agents.iter().find(|a| a.id == active_id).unwrap();
    assert_eq!(original.status, "working");
    assert_eq!(original.prompt_tokens, 7);
    assert!(matches.iter().any(|a| a.id != active_id && a.status == "done"));
}

#[test]
fn reconciled_stale_working_cleared_for_live_pid_wrong_cmdline() {
    let sb = sandbox("reuse-reconcile-wrong-cmdline");
    let mut state = crate::engine::state_for(&sb);
    let mut stale = agent(&format!("a{}-1", std::process::id()), "worker-one", Some("a1"), "w1", &sb.root, &sb.state, "working");
    stale.pending_question = Some("stale".into());
    state.agents.push(stale);
    ordust::save_state(&sb.state, &state).unwrap();
    let reconciled = ordust::reconcile_stale_status(&sb.state).unwrap();
    let row = reconciled.agents.iter().find(|a| a.name == "worker-one").unwrap();
    assert_eq!(row.status, "idle");
    assert_eq!(row.pending_question, None);
}

#[test]
fn agent_run_alive_checks_pid_and_cmdline_and_id_format() {
    use ordust::orchestration::runtime::{pid_alive, pid_matches};
    let sb = sandbox("reuse-liveness-helper");
    let script = sb.root.join("fake-agent.sh");
    fs::write(&script, "#!/bin/bash\nkill -STOP $$\n").unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    let mut active = std::process::Command::new(&script)
        .args(["run", "--name=worker-one", "--agent-id=ACTIVE_ID", "--state-dir", &sb.state.display().to_string()])
        .spawn().unwrap();
    let active_pid = active.id();
    let mut wrong = std::process::Command::new(&script)
        .args(["run", "--name=worker-two", "--agent-id=ACTIVE_ID", "--state-dir", &sb.state.display().to_string()])
        .spawn().unwrap();
    let wrong_pid = wrong.id();
    let mut a = agent("ACTIVE_ID", "worker-one", None, "w1", &sb.root, &sb.state, "working");
    a.pid = Some(active_pid);
    assert!(pid_alive(active_pid));
    assert!(pid_matches(active_pid, &a, &sb.state));
    assert!(!pid_matches(wrong_pid, &a, &sb.state));
    assert!(!pid_matches(999_999_999, &a, &sb.state));
    assert!(ordust::state::agent_run_alive_in(&a, &sb.state));
    a.id = "OTHER_ID".into();
    assert!(!ordust::state::agent_run_alive_in(&a, &sb.state));
    a.id = "no-pid".into();
    assert!(!ordust::state::agent_run_alive_in(&a, &sb.state));
    let _ = active.kill();
    let _ = active.wait();
    let _ = wrong.kill();
    let _ = wrong.wait();
}

#[test]
fn run_root_reuses_error_record_and_clears_pending_state() {
    let sb = sandbox("reuse-error-record");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("RECOVERED", Some("stop"))])], false);
    let mut state = crate::engine::state_for(&sb);
    let mut errored = agent("a9-1", "worker-one", Some("a1"), "w1", &sb.root, &sb.state, "error");
    errored.created = 2;
    errored.pending_question = Some("stale question".into());
    errored.pending_options = vec!["yes".into()];
    errored.pending_approval = Some(ordust::PendingApproval { tool: "bash".into(), summary: "stale".into() });
    errored.parent_notified = true;
    errored.prompt_tokens = 11;
    errored.model = Some("pinned-model".into());
    state.agents.push(errored);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "retry task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents.iter().filter(|a| a.name == "worker-one").count(), 1);
    let reused = saved.agents.iter().find(|a| a.id == "a9-1").unwrap();
    assert_eq!(reused.status, "done");
    assert!(reused.prompt_tokens >= 11);
    assert_eq!(reused.model.as_deref(), Some("pinned-model"));
    assert_eq!(reused.pending_question, None);
    assert!(reused.pending_options.is_empty());
    assert_eq!(reused.pending_approval, None);
    assert!(!reused.parent_notified);
}
