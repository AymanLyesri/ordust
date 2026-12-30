use crate::common::{sandbox, sse_response, text_frame, tool_frame, FakeServer, Reply, Sandbox};
use ordust::{load_state, save_state, Agent, State, Workspace};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn ordo_with(state: &Path, url: Option<&str>, bin: Option<&str>, args: &[&str], stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.arg("ordo").arg("--state-dir").arg(state).args(args)
        .env("ORDUST_STATE_DIR", state)
        .env("ORDUST_CONFIG", state.join("no-config.json"))
        .env("ORDUST_PERMISSION_MODE", "yolo");
    if let Some(url) = url {
        cmd.env("OPENAI_BASE_URL", url)
            .env("OPENAI_API_KEY", "test-key")
            .env("ORDUST_MODEL", "fake-model");
    }
    if let Some(bin) = bin {
        cmd.env("ORDUST_ORDO_AGENT_BIN", bin);
    }
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(body) = stdin {
        child.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn ordo(state: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    ordo_with(state, None, None, args, stdin)
}

fn ordo_server(state: &Path, url: &str, args: &[&str], stdin: Option<&str>) -> Output {
    ordo_with(state, Some(url), None, args, stdin)
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn seed_root(sb: &Sandbox, name: &str, profile: &str) -> Agent {
    let mut state = State {
        workspaces: vec![Workspace { id: "w1".into(), name: "proj".into(), path: sb.root.display().to_string(), system_prompt: None }],
        ..Default::default()
    };
    let mut agent = Agent {
        id: "a-root".into(), name: name.into(), workspace: "w1".into(),
        cwd: sb.root.display().to_string(), status: "idle".into(),
        session_file: sb.state.join("sessions/a-root.jsonl").display().to_string(),
        profile: profile.into(), generation: 1, ..Default::default()
    };
    state.agents.push(agent.clone());
    state.generations.insert(name.into(), 1);
    save_state(&sb.state, &state).unwrap();
    agent.status = "idle".into();
    agent
}

fn wait_until(cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if cond() { return; }
        std::thread::sleep(Duration::from_millis(40));
    }
    panic!("condition not met within 20s");
}

fn history(state_dir: &Path, agent_id: &str) -> Vec<crate::common::Message> {
    let path = state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
    let raw = fs::read_to_string(path).unwrap_or_default();
    raw.lines().filter_map(|l| serde_json::from_str(l).ok()).last().unwrap_or_default()
}

#[test]
fn ordo_agent_help_and_spawn_idle_child() {
    let sb = sandbox("ordo-cli-red");
    let help = ordo(&sb.state, &["-h"], None);
    assert!(help.status.success(), "{}", text(&help));
    let out = String::from_utf8_lossy(&help.stdout);
    assert!(out.contains("agent <actor-ref> spawn") && out.contains("agent list"), "{}", out);
    assert!(!out.contains("verify") && !out.contains("land") && !out.contains("brief"), "{}", out);
    assert!(load_state(&sb.state).unwrap().agents.is_empty());

    seed_root(&sb, "angel", "angel");
    let added = ordo(&sb.state, &["agent", "angel:01", "spawn", "worker-compact-pi", "worker"], None);
    assert!(added.status.success(), "{}", text(&added));
    assert!(text(&added).contains("spawned: worker-compact-pi:01 [idle] parent angel:01"), "{}", text(&added));
    let state = load_state(&sb.state).unwrap();
    let child = state.agents.iter().find(|a| a.name == "worker-compact-pi").unwrap();
    assert_eq!(ordust::agent_ref(child), "worker-compact-pi:01");
    assert_eq!(child.parent_id.as_deref(), Some("a-root"));
    assert_eq!(child.status, "idle");
    assert_eq!(child.profile, "worker");
    assert_eq!(child.cwd, sb.root.display().to_string());
    assert_eq!(state.generations.get("worker-compact-pi"), Some(&1));
    assert!(!child.pid.is_some_and(ordust::orchestration::runtime::pid_alive));
    let list = ordo(&sb.state, &["agent", "list"], None);
    assert!(text(&list).contains("worker-compact-pi:01\tidle\tworker\tangel:01"), "{}", text(&list));
}

#[test]
fn generation_never_reused_after_retire_and_old_state_loads() {
    let sb = sandbox("ordo-gen-retire");
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    fs::write(sb.state.join("state.json"), r#"{
        "agents": [{
            "id": "a-root", "name": "angel", "parent_id": null, "workspace": "w1",
            "cwd": "/tmp/ordust-scratch", "status": "idle", "session_file": "/tmp/ordust-scratch/sessions/a-root.jsonl",
            "created": 1, "acceptance_cmd": "echo old"
        }],
        "workspaces": [{"id": "w1", "name": "proj", "path": "/tmp/ordust-scratch", "system_prompt": null, "acceptance_cmd": "echo old", "verify": null}],
        "acceptance_timeout_s": 600
    }"#).unwrap();
    let first = ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    assert!(first.status.success(), "{}", text(&first));
    let session = sb.state.join("sessions/a-worker-1.jsonl");
    fs::write(&session, "[]\n").unwrap();
    let retired = ordo(&sb.state, &["agent", "angel:01", "retire", "worker:01"], None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(session.exists(), "retire must keep session JSONL");
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.generations.get("worker"), Some(&1));
    assert!(!state.agents.iter().any(|a| a.name == "worker"));
    let second = ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    assert!(second.status.success(), "{}", text(&second));
    assert!(text(&second).contains("worker:02"), "{}", text(&second));
}

#[test]
fn actor_ancestor_profile_allowlist_and_ref_errors() {
    let sb = sandbox("ordo-auth");
    seed_root(&sb, "angel", "angel");
    assert!(ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None).status.success());
    let allowed_child = ordo(&sb.state, &["agent", "worker:01", "spawn", "scout", "scout"], None);
    assert!(allowed_child.status.success(), "{}", text(&allowed_child));
    let denied = ordo(&sb.state, &["agent", "worker:01", "spawn", "reviewer", "reviewer"], None);
    assert!(!denied.status.success() && text(&denied).contains("cannot spawn"), "{}", text(&denied));
    let bad_ref = ordo(&sb.state, &["agent", "angel:99", "pause", "worker:01"], None);
    assert!(!bad_ref.status.success() && text(&bad_ref).contains("no such agent"), "{}", text(&bad_ref));
    let malformed = ordo(&sb.state, &["agent", "angel", "list"], None);
    assert!(!malformed.status.success() && text(&malformed).contains("unknown agent command"), "{}", text(&malformed));
    let unrelated = ordo(&sb.state, &["agent", "scout:01", "message", "worker:01", "hi"], None);
    assert!(!unrelated.status.success() && text(&unrelated).contains("not self or descendant"), "{}", text(&unrelated));
}

#[test]
fn message_starts_exact_session_and_next_message_reuses_it() {
    let sb = sandbox("ordo-message-reuse");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("FIRST_REPLY", Some("stop"))]),
        Reply::sse(&[text_frame("SECOND_REPLY", Some("stop"))]),
    ]);
    let out = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01"], Some("FIRST_PROMPT\n"));
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("started: worker:01 pid"), "{}", text(&out));
    wait_until(|| load_state(&sb.state).ok()
        .is_some_and(|s| s.agents.iter().any(|a| a.name == "worker" && a.status == "done")));
    let state = load_state(&sb.state).unwrap();
    let child = state.agents.iter().find(|a| a.name == "worker").unwrap();
    let session = child.session_file.clone();
    let id = child.id.clone();
    assert_eq!(state.agents.len(), 2, "message must not create duplicate agents");
    assert!(history(&sb.state, &id).iter().any(|m| m.content.as_deref() == Some("FIRST_PROMPT\n")));
    let out2 = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01", "SECOND_PROMPT"], None);
    assert!(out2.status.success(), "{}", text(&out2));
    wait_until(|| load_state(&sb.state).ok()
        .is_some_and(|s| s.agents.iter().any(|a| a.id == id && a.status == "done" && a.prompt_tokens > 0)));
    let h = history(&sb.state, &id);
    assert!(h.iter().any(|m| m.content.as_deref() == Some("SECOND_PROMPT")), "{:?}", h.iter().map(|m| m.content.as_deref()).collect::<Vec<_>>());
    assert_eq!(fs::read_to_string(&session).unwrap().lines().count(), h.iter().filter(|m| m.role == "user").count().max(1));
}

#[test]
fn busy_messages_queue_fifo_and_drain_when_turn_ends() {
    let sb = sandbox("ordo-queue-fifo");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(600), sse_response(&[text_frame("R1", Some("stop"))])),
        Reply::sse(&[text_frame("R2", Some("stop"))]),
        Reply::sse(&[text_frame("R3", Some("stop"))]),
    ]);
    let out = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01"], Some("MSG_ONE"));
    assert!(out.status.success(), "{}", text(&out));
    let queued1 = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01", "MSG_TWO"], None);
    assert!(text(&queued1).contains("queued: worker:01"), "{}", text(&queued1));
    let queued2 = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01", "MSG_THREE"], None);
    assert!(text(&queued2).contains("queued: worker:01"), "{}", text(&queued2));
    let id = load_state(&sb.state).unwrap().agents.iter().find(|a| a.name == "worker").unwrap().id.clone();
    wait_until(|| {
        let h = history(&sb.state, &id);
        ["MSG_ONE", "MSG_TWO", "MSG_THREE"].iter().all(|m| h.iter().any(|x| x.content.as_deref() == Some(*m)))
    });
    let h = history(&sb.state, &id);
    let users: Vec<&str> = h.iter()
        .filter(|m| m.role == "user").filter_map(|m| m.content.as_deref()).collect();
    assert_eq!(users, vec!["MSG_ONE", "MSG_TWO", "MSG_THREE"], "{:?}", users);
}

#[test]
fn pause_holds_new_work_and_resume_drains_queue() {
    let sb = sandbox("ordo-pause-resume");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    let paused = ordo(&sb.state, &["agent", "angel:01", "pause", "worker:01"], None);
    assert!(paused.status.success(), "{}", text(&paused));
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.agents.iter().find(|a| a.name == "worker").unwrap().status, "paused");
    let id = state.agents.iter().find(|a| a.name == "worker").unwrap().id.clone();
    let flag = sb.state.join("ordo/paused").join(format!("{}.flag", id));
    assert!(flag.exists());
    let queued = ordo(&sb.state, &["agent", "angel:01", "message", "worker:01", "HELD_WORK"], None);
    assert!(text(&queued).contains("queued: worker:01"), "{}", text(&queued));
    assert_eq!(load_state(&sb.state).unwrap().agents.iter().find(|a| a.id == id).unwrap().queue,
        vec!["HELD_WORK".to_string()]);
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("RESUMED_REPLY", Some("stop"))])]);
    let resumed = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "resume", "worker:01"], None);
    assert!(resumed.status.success(), "{}", text(&resumed));
    assert!(!flag.exists());
    wait_until(|| load_state(&sb.state).ok()
        .is_some_and(|s| s.agents.iter().any(|a| a.id == id && a.status == "done")));
    assert!(history(&sb.state, &id).iter().any(|m| m.content.as_deref() == Some("HELD_WORK")));
}

#[test]
fn retire_verifies_pid_before_kill_and_removes_tree_only() {
    let sb = sandbox("ordo-retire-verify");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    let id = load_state(&sb.state).unwrap().agents.iter().find(|a| a.name == "worker").unwrap().id.clone();
    let flag = sb.state.join("ordo/paused").join(format!("{}.flag", id));
    fs::create_dir_all(flag.parent().unwrap()).unwrap();
    fs::write(&flag, &id).unwrap();
    let script = sb.root.join("fake-agent.sh");
    fs::write(&script, "#!/bin/bash\nsleep 60 &\nwait $!\n").unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    let mut foreign = Command::new(&script).spawn().unwrap();
    let mut matching = Command::new(&script)
        .args(["run", "--name=worker", &format!("--agent-id={}", id),
            "--state-dir", &sb.state.display().to_string()])
        .spawn().unwrap();
    let mut state = load_state(&sb.state).unwrap();
    state.agents.iter_mut().find(|a| a.id == id).unwrap().pid = Some(matching.id());
    save_state(&sb.state, &state).unwrap();
    let refused = ordo(&sb.state, &["agent", "angel:01", "retire", "angel:01"], None);
    assert!(!refused.status.success() && text(&refused).contains("--recursive"), "{}", text(&refused));
    let out = ordo(&sb.state, &["agent", "angel:01", "retire", "worker:01"], None);
    assert!(out.status.success(), "{}", text(&out));
    assert!(ordust::orchestration::runtime::pid_alive(foreign.id()), "foreign pid must survive");
    wait_until(|| !ordust::orchestration::runtime::pid_alive(matching.id()));
    assert!(!flag.exists());
    let state = load_state(&sb.state).unwrap();
    assert!(state.agents.iter().all(|a| a.name != "worker"));
    assert_eq!(state.generations.get("worker"), Some(&1));
    let _ = foreign.kill();
    let _ = foreign.wait();
    let _ = matching.wait();
}

#[test]
fn spawned_child_cwd_is_used_by_detached_run_tools() {
    let sb = sandbox("ordo-child-cwd");
    seed_root(&sb, "angel", "angel");
    let target = sb.root.join("nested/child-work");
    fs::create_dir_all(&target).unwrap();
    let added = ordo(&sb.state,
        &["agent", "angel:01", "spawn", "worker", "worker", "--cwd", &target.display().to_string()], None);
    assert!(added.status.success(), "{}", text(&added));
    let server = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("call-pwd"), Some("bash"),
            Some(r#"{"command":"pwd"}"#), Some("tool_calls"))]),
        Reply::sse(&[text_frame("DONE", Some("stop"))]),
    ]);
    let out = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "message", "worker:01", "WHERE"], None);
    assert!(out.status.success(), "{}", text(&out));
    let id = load_state(&sb.state).unwrap().agents.iter().find(|a| a.name == "worker").unwrap().id.clone();
    let expected = fs::canonicalize(&target).unwrap().display().to_string();
    wait_until(|| history(&sb.state, &id).iter().any(|m| m.role == "tool"
        && m.content.as_deref().unwrap_or_default().lines().any(|l| l.trim() == expected)));
}

#[test]
fn launch_failure_restores_status_and_retains_queued_prompt() {
    let sb = sandbox("ordo-launch-fail");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    let bad = sb.root.join("missing-ordust-bin");
    let out = ordo_with(&sb.state, None, Some(&bad.display().to_string()),
        &["agent", "angel:01", "message", "worker:01", "KEEP_ME"], None);
    assert!(!out.status.success(), "{}", text(&out));
    let worker = load_state(&sb.state).unwrap().agents.into_iter().find(|a| a.name == "worker").unwrap();
    assert_eq!(worker.status, "idle");
    assert_eq!(worker.queue, vec!["KEEP_ME".to_string()]);
    assert!(worker.pid.is_none());

    let paused = ordo(&sb.state, &["agent", "angel:01", "pause", "worker:01"], None);
    assert!(paused.status.success(), "{}", text(&paused));
    let resumed = ordo_with(&sb.state, None, Some(&bad.display().to_string()),
        &["agent", "angel:01", "resume", "worker:01"], None);
    assert!(!resumed.status.success(), "{}", text(&resumed));
    let worker = load_state(&sb.state).unwrap().agents.into_iter().find(|a| a.name == "worker").unwrap();
    assert_eq!(worker.status, "paused");
    assert_eq!(worker.queue, vec!["KEEP_ME".to_string()]);
}

#[test]
fn resume_promotes_only_target_and_list_does_not_promote() {
    let sb = sandbox("ordo-resume-scope");
    seed_root(&sb, "angel", "angel");
    ordo(&sb.state, &["agent", "angel:01", "spawn", "worker", "worker"], None);
    ordo(&sb.state, &["agent", "angel:01", "spawn", "scout", "scout"], None);
    ordo(&sb.state, &["agent", "angel:01", "pause", "worker:01"], None);
    ordo(&sb.state, &["agent", "angel:01", "pause", "scout:01"], None);
    ordo(&sb.state, &["agent", "angel:01", "message", "worker:01", "WORKER_WORK"], None);
    ordo(&sb.state, &["agent", "angel:01", "message", "scout:01", "SCOUT_WORK"], None);
    let listed = ordo(&sb.state, &["agent", "list"], None);
    assert!(listed.status.success(), "{}", text(&listed));
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.agents.iter().find(|a| a.name == "worker").unwrap().status, "paused");
    assert_eq!(state.agents.iter().find(|a| a.name == "scout").unwrap().status, "paused");
    let server = FakeServer::start(vec![
        Reply::Delay(Duration::from_millis(300), sse_response(&[text_frame("WORKER_DONE", Some("stop"))])),
    ]);
    let resumed = ordo_server(&sb.state, &server.url,
        &["agent", "angel:01", "resume", "worker:01"], None);
    assert!(resumed.status.success(), "{}", text(&resumed));
    assert!(text(&resumed).contains("resumed: worker:01 (1 queued started)"), "{}", text(&resumed));
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.agents.iter().find(|a| a.name == "scout").unwrap().status, "paused");
    assert_eq!(state.agents.iter().find(|a| a.name == "scout").unwrap().queue, vec!["SCOUT_WORK".to_string()]);
    let id = state.agents.iter().find(|a| a.name == "worker").unwrap().id.clone();
    wait_until(|| history(&sb.state, &id).iter().any(|m| m.content.as_deref() == Some("WORKER_WORK")));
}

#[test]
fn merged_state_allocates_generations_against_disk() {
    let sb = sandbox("ordo-merge-gen");
    let mut disk = State::default();
    disk.generations.insert("worker".into(), 5);
    save_state(&sb.state, &disk).unwrap();
    let mut snapshot = State::default();
    snapshot.generations.insert("worker".into(), 1);
    let mut agent = Agent {
        id: "a-snap".into(), name: "worker".into(), cwd: sb.root.display().to_string(),
        status: "working".into(), generation: 1, ..Default::default()
    };
    agent.created = 10;
    snapshot.agents.push(agent);
    let owned = HashSet::from(["a-snap".to_string()]);
    ordust::state::save_merged_state(&sb.state, &snapshot, &owned).unwrap();
    let merged = load_state(&sb.state).unwrap();
    assert_eq!(ordust::agent_ref(&merged.agents[0]), "worker:06");
    assert_eq!(merged.generations.get("worker"), Some(&6));
}

#[test]
fn old_ordo_commands_are_rejected_and_usage_is_streamlined() {
    let sb = sandbox("ordo-old-commands");
    for cmd in ["status", "start", "dispatch", "report", "verify", "land", "retire"] {
        let out = ordo(&sb.state, &[cmd], None);
        assert!(!out.status.success(), "old command {} should fail", cmd);
        assert!(text(&out).contains("unknown ordo command"), "{}", text(&out));
    }
    let help = Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    let top = String::from_utf8_lossy(&help.stdout);
    assert!(top.contains("ordust ordo") && top.contains("agent <actor-ref> spawn"));
    assert!(!top.contains("acceptance_timeout_s") && !top.contains("ordust ordo verify"));
}
