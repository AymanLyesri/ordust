use crate::engine::{agent, config, sandbox, sse_response, text_frame, FakeServer};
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
fn run_root_with_parent_does_not_reuse_active_working_agent() {
    let sb = sandbox("reuse-active-working");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    let server = FakeServer::start(vec![sse_response(&[text_frame("NEW", Some("stop"))])], false);
    let mut state = crate::engine::state_for(&sb);
    let active_id = format!("a{}-1", std::process::id());
    let mut active = agent(&active_id, "worker-one", Some("a1"), "w1", &sb.root, &sb.state, "working");
    active.created = 2;
    active.prompt_tokens = 7;
    state.agents.push(active);
    ordust::save_state(&sb.state, &state).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    ordust::engine::run_root_with_parent(&config(&server.url), "task", "worker-one", &sb.state,
        Some("a1"), Some("worker"), &mut out, &mut err).unwrap();
    let saved = load_state(&sb.state).unwrap();
    let matches: Vec<_> = saved.agents.iter().filter(|a| a.name == "worker-one").collect();
    assert_eq!(matches.len(), 2, "active working agent must not be reused");
    let original = saved.agents.iter().find(|a| a.id == active_id).unwrap();
    assert_eq!(original.status, "working");
    assert_eq!(original.prompt_tokens, 7);
    assert!(matches.iter().any(|a| a.id != active_id && a.status == "done"));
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
