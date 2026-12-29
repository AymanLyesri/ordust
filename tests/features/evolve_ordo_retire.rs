use super::{brief, fake_agent, ordo, registry, scratch, text, wait_dead};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

#[test]
fn retire_matches_exact_family_cmdline_only() {
    use ordust::orchestration::registry::{cmdline_matches, pid_alive};
    let family = "worker-slice-one";
    let valid = ["ordust", "run", "--name", family, "--profile", "worker", "--state-dir", "/tmp/x"]
        .map(str::to_string);
    assert!(cmdline_matches(&valid, family));
    let inline = ["/tmp/fake-agent.sh", "run", "--name=worker-slice-one", "--profile=worker"]
        .map(str::to_string);
    assert!(cmdline_matches(&inline, family));
    let cases: &[(&[&str], bool)] = &[
        (&["ordust"], false),
        (&["ordust", "ordo", "status"], false),
        (&["ordust", "run", "--name", "worker-other", "--profile", "worker"], false),
        (&["ordust", "run", "--name", family, "--profile", "foreman"], false),
        (&["ordust", "--name", family, "--profile", "worker"], false),
        (&["ordust", "run", "--name", family], false),
        (&["some/ordust-evolve/script.sh", "sleep", "30"], false),
    ];
    for (args, expected) in cases {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        assert_eq!(cmdline_matches(&owned, family), *expected, "{:?}", args);
    }

    let dir = scratch("retire-foreign");
    let state = dir.join("state");
    let start = ordo(&state, &["start", "worker", "safe-one"], Some(&brief("SAFE")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let script = fake_agent(&dir, "#!/bin/bash\nexec sleep 2\n");
    let mut foreign = Command::new(&script).spawn().unwrap();
    let pid = foreign.id();
    let mut reg = registry(&state);
    reg["worker-safe-one"]["pid"] = serde_json::json!(pid);
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let out = ordo(&state, &["retire", "safe-one"], None, None);
    assert!(out.status.success(), "{}", text(&out));
    assert!(pid_alive(pid), "foreign pid must not be killed");
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(pid as u64);
    let _ = foreign.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retire_removes_agent_record_from_state_json_and_keeps_registry_and_session() {
    let dir = scratch("retire-state-link");
    let state = dir.join("state");
    let started = ordo(&state, &["start", "worker", "linked-one"], Some(&brief("LINK")),
        Some("/bin/true"));
    assert!(started.status.success(), "{}", text(&started));

    let mut disk = ordust::load_state(&state).unwrap();
    disk.agents.push(ordust::Agent {
        id: "a100-linked".into(),
        name: "worker-linked-one".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: "idle".into(),
        session_file: state.join("sessions/a100-linked.jsonl").display().to_string(),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None,
        pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0,
        profile: "worker".into(),
        parent_notified: false,
    });
    disk.agents.push(ordust::Agent {
        id: "a999-other".into(),
        name: "worker-other".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: "idle".into(),
        session_file: state.join("sessions/a999-other.jsonl").display().to_string(),
        created: 2,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None,
        pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0,
        profile: "worker".into(),
        parent_notified: false,
    });
    disk.ui.selected_agent = Some("a999-other".into());
    ordust::save_state(&state, &disk).unwrap();
    let session = state.join("sessions/a999-other.jsonl");
    fs::create_dir_all(session.parent().unwrap()).unwrap();
    fs::write(&session, "[]\n").unwrap();
    let target_session = disk.agents.iter().find(|a| a.name == "worker-linked-one")
        .map(|a| PathBuf::from(&a.session_file)).unwrap();
    fs::create_dir_all(target_session.parent().unwrap()).unwrap();
    fs::write(&target_session, "[]\n").unwrap();

    let retired = ordo(&state, &["retire", "linked-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(text(&retired).contains("state.json: removed 1 agent record(s) for worker-linked-one"), "{}", text(&retired));
    let after = ordust::load_state(&state).unwrap();
    assert!(!after.agents.iter().any(|a| a.name == "worker-linked-one"));
    assert!(after.agents.iter().any(|a| a.name == "worker-other"));
    assert_eq!(after.ui.selected_agent.as_deref(), Some("a999-other"));
    assert_eq!(registry(&state)["worker-linked-one"]["stage"], "retired");
    assert!(session.exists(), "sessions must stay on disk");
    assert!(target_session.exists(), "retired agent session must stay on disk");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retire_keeps_agent_record_when_run_is_still_active() {
    let dir = scratch("retire-active");
    let state = dir.join("state");
    let other_state = dir.join("other-state");
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\nwhile [ ! -f '{}' ]; do sleep 0.1; done\n",
        release.display()));
    let started = ordo(&state, &["start", "worker", "active-one"], Some(&brief("ACTIVE")),
        Some(script.to_str().unwrap()));
    assert!(started.status.success(), "{}", text(&started));
    let other_started = ordo(&other_state, &["start", "worker", "active-one"],
        Some(&brief("ACTIVE")), Some(script.to_str().unwrap()));
    assert!(other_started.status.success(), "{}", text(&other_started));
    let pid = registry(&state)["worker-active-one"]["pid"].as_u64().unwrap();
    let other_pid = registry(&other_state)["worker-active-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if ordust::orchestration::registry::pid_matches(pid as u32, "worker-active-one")
            && ordust::orchestration::registry::pid_matches(other_pid as u32, "worker-active-one") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ordust::orchestration::registry::pid_matches(other_pid as u32, "worker-active-one"));
    let agent_id = format!("a{}-active", other_pid);
    let mut disk = ordust::load_state(&state).unwrap();
    disk.agents.push(ordust::Agent {
        id: agent_id.clone(),
        name: "worker-active-one".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: "working".into(),
        session_file: state.join(format!("sessions/{}.jsonl", agent_id)).display().to_string(),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None,
        pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0,
        profile: "worker".into(),
        parent_notified: false,
    });
    ordust::save_state(&state, &disk).unwrap();

    let retired = ordo(&state, &["retire", "active-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(!text(&retired).contains("state.json: removed"), "{}", text(&retired));
    let after = ordust::load_state(&state).unwrap();
    assert!(after.agents.iter().any(|a| a.id == agent_id),
        "active agent record must not be removed while its matching run is alive");
    assert_eq!(registry(&state)["worker-active-one"]["stage"], "retired");
    fs::write(&release, b"go").unwrap();
    for p in [pid, other_pid] {
        let _ = Command::new("kill").args(["-TERM", &p.to_string()]).stderr(Stdio::null()).status();
        wait_dead(p);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retire_without_matching_agent_record_succeeds() {
    let dir = scratch("retire-no-agent");
    let state = dir.join("state");
    let started = ordo(&state, &["start", "worker", "lonely-one"], Some(&brief("LONELY")),
        Some("/bin/true"));
    assert!(started.status.success(), "{}", text(&started));
    let retired = ordo(&state, &["retire", "lonely-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert_eq!(registry(&state)["worker-lonely-one"]["stage"], "retired");
    assert!(!state.join("state.json").exists());
    let _ = fs::remove_dir_all(&dir);
}
