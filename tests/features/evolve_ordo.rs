use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "evolve_ordo_verify.rs"]
mod verify_land;
#[path = "evolve_ordo_hardening.rs"]
mod hardening;

static COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn scratch(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/ordust-evolve-ordo-{}-{}", tag, n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ordust")
}

pub fn brief(marker: &str) -> String {
    format!("lands: worktree /tmp/x branch feat\nseam-owner: foreman\n\n## Decisions\n{}\n\n## Verifiable check\n```bash\ncargo test --test features evolve_ordo\n```\n", marker)
}

pub fn report(status: &str, summary: &str) -> String {
    format!("status: {}\nsummary: {}\nhead: abc1234\n\nbody\n", status, summary)
}

pub fn ordo(state: &Path, args: &[&str], stdin: Option<&str>, agent_bin: Option<&str>) -> Output {
    let mut cmd = Command::new(bin());
    cmd.arg("ordo").args(args).arg("--state-dir").arg(state)
        .env("ORDUST_STATE_DIR", state)
        .env("ORDUST_CONFIG", state.join("no-config.json"));
    if let Some(b) = agent_bin {
        cmd.env("ORDUST_ORDO_AGENT_BIN", b);
    }
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(body) = stdin {
        child.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

pub fn ordo_as(state: &Path, args: &[&str], stdin: Option<&str>, agent_bin: Option<&str>, agent_id: Option<&str>) -> Output {
    let mut cmd = Command::new(bin());
    cmd.arg("ordo").args(args).arg("--state-dir").arg(state)
        .env("ORDUST_STATE_DIR", state)
        .env("ORDUST_CONFIG", state.join("no-config.json"));
    if let Some(b) = agent_bin {
        cmd.env("ORDUST_ORDO_AGENT_BIN", b);
    }
    if let Some(id) = agent_id {
        cmd.env("ORDUST_AGENT_ID", id);
    }
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(body) = stdin {
        child.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

pub fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

pub fn registry(state: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(state.join("ordo/registry.json")).unwrap()).unwrap()
}

pub fn wait_dead(pid: u64) {
    for _ in 0..100 {
        if !ordust::orchestration::registry::pid_alive(pid as u32) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("pid {} stayed alive", pid);
}

pub fn fake_agent(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("fake-agent.sh");
    let body = body.strip_prefix("#!/bin/bash\n").unwrap_or(body);
    let script = format!("#!/bin/bash\n(sleep 120; grep -qa fake-agent.sh /proc/$$/cmdline 2>/dev/null && kill -9 $$ 2>/dev/null) >/dev/null 2>&1 </dev/null &\n_wd=$!\ntrap 'kill $_wd 2>/dev/null' EXIT\n{}\n", body);
    fs::write(&path, script).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

pub fn argv_holder(dir: &Path) -> PathBuf {
    let path = dir.join("argv-holder");
    if path.exists() {
        return path;
    }
    let status = Command::new("cc").args(["-o"])
        .arg(&path).arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/features/argv_holder.c"))
        .status().unwrap();
    assert!(status.success(), "cannot compile argv holder");
    path
}

#[test]
fn help_and_input_validation() {
    let state = scratch("help");
    let help = Command::new(bin()).arg("--help").output().unwrap();
    assert!(help.status.success());
    let top = String::from_utf8_lossy(&help.stdout);
    for token in ["ordust ordo", "status", "start", "dispatch", "report", "verify", "land", "retire", "--profile"] {
        assert!(top.contains(token), "missing {} in {}", token, top);
    }
    let sub = ordo(&state, &["--help"], None, None);
    assert!(sub.status.success());
    let sub_text = text(&sub);
    assert!(sub_text.contains("usage: ordust ordo") && sub_text.contains("status [--json]")
        && sub_text.contains("ORDUST_ORDO_AGENT_BIN"), "{}", sub_text);
    let status = ordo(&state, &["status", "--json"], None, None);
    assert!(status.status.success());
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "{}");
    for args in [
        vec!["start", "wizard", "alfa"],
        vec!["start", "worker", "BAD-SLUG"],
        vec!["report", "worker", "alfa"],
        vec!["unknown"],
    ] {
        let stdin = if args[0] == "start" || args[0] == "report" { Some(brief("bad")) } else { None };
        let out = ordo(&state, &args, stdin.as_deref(), Some("/bin/true"));
        assert!(!out.status.success(), "expected failure for {:?}: {}", args, text(&out));
    }
    let missing_header = ordo(&state, &["start", "worker", "alfa"], Some("no headers here\n"), Some("/bin/true"));
    assert!(!missing_header.status.success());
    assert!(text(&missing_header).contains("seam-owner:"));
}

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
fn start_saves_registry_before_spawn() {
    let dir = scratch("save-first");
    let state = dir.join("state");
    fs::create_dir_all(state.join("ordo/registry.json")).unwrap();
    let marker = dir.join("spawned.txt");
    let script = fake_agent(&dir, &format!("#!/bin/bash\ntouch '{}'\n", marker.display()));
    let out = ordo(&state, &["start", "worker", "no-save"], Some(&brief("NOSAVE")), Some(script.to_str().unwrap()));
    assert!(!out.status.success(), "{}", text(&out));
    assert!(!marker.exists(), "agent must not spawn when registry save fails");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn start_spawn_args_stdin_log_and_retire() {
    let dir = scratch("spawn");
    let state = dir.join("state");
    let args_file = dir.join("args.txt");
    let stdin_file = dir.join("stdin.txt");
    let mark_file = dir.join("mark.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\nprintf '%s\\n' \"$@\" >> \"{}\"\ncat > \"{}\"\necho ran | tee -a \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.1; done\n",
        args_file.display(), stdin_file.display(), mark_file.display(), release.display()));
    let started = ordo(&state, &["start", "worker", "slice-one", "--task", "do it",
        "--scope", "{\"acceptance\":true}", "--acceptance-cmd", "echo ok", "--acceptance-timeout", "30"],
        Some(&brief("SPAWN_MARKER")), Some(script.to_str().unwrap()));
    assert!(started.status.success(), "{}", text(&started));
    assert!(text(&started).contains("started: worker-slice-one pid"));
    let reg = registry(&state);
    let rec = &reg["worker-slice-one"];
    assert_eq!(rec["role"], "worker");
    assert_eq!(rec["task"], "do it");
    assert_eq!(rec["scope"]["acceptance"], true);
    assert_eq!(rec["acceptance_cmd"], "echo ok");
    assert_eq!(rec["acceptance_timeout"], 30);
    assert!(rec["pid"].as_u64().unwrap() > 0);
    let pid = rec["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if mark_file.exists() && fs::read_to_string(&stdin_file).unwrap_or_default().contains("SPAWN_MARKER") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let args = fs::read_to_string(&args_file).unwrap_or_default();
    assert!(args.contains("run\n--name\nworker-slice-one\n--profile\nworker\n--state-dir\n"), "{}", args);
    let stdin = fs::read_to_string(&stdin_file).unwrap_or_default();
    assert!(stdin.contains("lands: worktree /tmp/x") && stdin.contains("## Report"));
    let log = fs::read_to_string(state.join("ordo/logs/worker-slice-one.log")).unwrap_or_default();
    assert!(log.contains("ran"), "{}", log);
    let brief_path = state.join("ordo/briefs/worker-slice-one.md");
    assert!(brief_path.exists());
    assert_eq!(rec["brief"], brief_path.display().to_string());
    let retired = ordo(&state, &["retire", "slice-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(text(&retired).contains("worker-slice-one -> retired"));
    assert_eq!(registry(&state)["worker-slice-one"]["stage"], "retired");
    fs::write(&release, b"go").unwrap();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
}

#[test]
fn retire_removes_agent_record_from_state_json_and_keeps_registry_and_session() {
    let dir = scratch("retire-state-link");
    let state = dir.join("state");
    let holder = argv_holder(&dir);
    let cmdline = format!("run --name worker-linked-one --profile worker --state-dir {}", state.display());
    let runner = fake_agent(&dir, &format!("#!/bin/bash\ntrap - EXIT\nexec -a 'ordust' '{}' {}\n",
        holder.display(), cmdline));
    let started = ordo(&state, &["start", "worker", "linked-one"], Some(&brief("LINK")),
        Some(runner.to_str().unwrap()));
    assert!(started.status.success(), "{}", text(&started));
    let pid = registry(&state)["worker-linked-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if ordust::orchestration::registry::pid_matches(pid as u32, "worker-linked-one") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ordust::orchestration::registry::pid_matches(pid as u32, "worker-linked-one"));

    let mut disk = ordust::load_state(&state).unwrap();
    disk.agents.push(ordust::Agent {
        id: format!("a{}-linked", pid),
        name: "worker-linked-one".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: "idle".into(),
        session_file: state.join(format!("sessions/a{}-linked.jsonl", pid)).display().to_string(),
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
    wait_dead(pid);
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
    let holder = argv_holder(&dir);
    let cmdline = format!("run --name worker-active-one --profile worker --state-dir {}", state.display());
    let live_script = fake_agent(&dir, &format!("#!/bin/bash\nexec -a 'ordust' '{}' {}\n",
        holder.display(), cmdline));
    let mut live = Command::new(&live_script).spawn().unwrap();
    let live_pid = live.id();
    let agent_id = format!("a{}-active", live_pid);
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
    let mut reg = registry(&state);
    reg["worker-active-one"]["pid"] = serde_json::json!(live_pid + 1);
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    for _ in 0..50 {
        if ordust::orchestration::registry::pid_matches(live_pid, "worker-active-one") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ordust::orchestration::registry::pid_matches(live_pid, "worker-active-one"));

    let retired = ordo(&state, &["retire", "active-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(!text(&retired).contains("state.json: removed"), "{}", text(&retired));
    let after = ordust::load_state(&state).unwrap();
    assert!(after.agents.iter().any(|a| a.id == agent_id),
        "active agent record must not be removed while its matching run is alive");
    assert_eq!(registry(&state)["worker-active-one"]["stage"], "retired");
    let _ = Command::new("kill").args(["-TERM", &live_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(live_pid as u64);
    let _ = live.wait();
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

#[test]
fn start_captures_caller_parent_and_passes_ordust_parent_id() {
    let dir = scratch("parent-start");
    let state = dir.join("state");
    let env_file = dir.join("env.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\nprintf 'PARENT=%s\\nSTATE=%s\\n' \"$ORDUST_PARENT_ID\" \"$ORDUST_STATE_DIR\" > '{}'\nwhile [ ! -f '{}' ]; do sleep 0.1; done\n",
        env_file.display(), release.display()));
    let started = ordo_as(&state, &["start", "worker", "child-one"], Some(&brief("CHILD")),
        Some(script.to_str().unwrap()), Some("a1-caller"));
    assert!(started.status.success(), "{}", text(&started));
    assert_eq!(registry(&state)["worker-child-one"]["parent_id"], "a1-caller");
    let pid = registry(&state)["worker-child-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if env_file.exists() { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let env = fs::read_to_string(&env_file).unwrap_or_default();
    assert!(env.contains(&format!("PARENT=a1-caller")), "{}", env);
    assert!(env.contains(&format!("STATE={}", state.display())), "{}", env);
    fs::write(&release, b"go").unwrap();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
}

#[test]
fn dispatch_queue_promotion_preserves_parent_id() {
    let dir = scratch("parent-queue");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\nprintf 'PARENT=%s\\nCALL\\n' \"$ORDUST_PARENT_ID\" >> '{}'\nwhile [ ! -f '{}' ]; do sleep 0.1; done\n",
        calls.display(), release.display()));
    let first = ordo_as(&state, &["dispatch", "worker", "child-two"], Some(&brief("FIRST")),
        Some(script.to_str().unwrap()), Some("a1-caller"));
    assert!(first.status.success(), "{}", text(&first));
    let pid = registry(&state)["worker-child-two"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if fs::read_to_string(&calls).unwrap_or_default().contains("CALL") { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let queued = ordo_as(&state, &["dispatch", "worker", "child-two"], Some(&brief("SECOND")),
        Some(script.to_str().unwrap()), Some("a1-caller"));
    assert!(queued.status.success(), "{}", text(&queued));
    assert_eq!(registry(&state)["worker-child-two"]["parent_id"], "a1-caller");
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    for _ in 0..60 {
        if !ordust::orchestration::registry::pid_alive(pid as u32) { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let status = ordo(&state, &["status"], None, Some(script.to_str().unwrap()));
    assert!(status.status.success(), "{}", text(&status));
    assert_eq!(registry(&state)["worker-child-two"]["parent_id"], "a1-caller");
    let promoted_pid = registry(&state)["worker-child-two"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if fs::read_to_string(&calls).unwrap_or_default().matches("CALL").count() >= 2 { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let calls_text = fs::read_to_string(&calls).unwrap_or_default();
    assert_eq!(calls_text.matches("PARENT=a1-caller").count(), 2, "{}", calls_text);
    fs::write(&release, b"go").unwrap();
    let _ = Command::new("kill").args(["-TERM", &promoted_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(promoted_pid);
}

#[test]
fn dispatch_queue_and_promotion_on_status() {
    let dir = scratch("queue");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\ncat >/dev/null\nprintf '%s\\n' \"call\" >> \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.1; done\n",
        calls.display(), release.display()));
    let first = ordo(&state, &["dispatch", "foreman", "queue-one"], Some(&brief("FIRST_BRIEF")), Some(script.to_str().unwrap()));
    assert!(first.status.success(), "{}", text(&first));
    let pid = registry(&state)["foreman-queue-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if fs::read_to_string(&calls).unwrap_or_default().contains("call") { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let queued = ordo(&state, &["dispatch", "foreman", "queue-one"], Some(&brief("SECOND_BRIEF")), Some(script.to_str().unwrap()));
    assert!(queued.status.success(), "{}", text(&queued));
    assert!(text(&queued).contains("queued: foreman-queue-one"));
    assert!(registry(&state)["foreman-queue-one"]["pending"].is_string());
    assert!(fs::read_dir(state.join("ordo/pending")).unwrap().count() >= 1);
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    for _ in 0..60 {
        if !ordust::orchestration::registry::pid_alive(pid as u32) { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    fs::write(&release, b"go").unwrap();
    let status = ordo(&state, &["status"], None, Some(script.to_str().unwrap()));
    assert!(status.status.success(), "{}", text(&status));
    assert!(text(&status).contains("promoted: foreman-queue-one"), "{}", text(&status));
    assert!(registry(&state)["foreman-queue-one"]["pending"].is_null());
    assert!(fs::read_to_string(state.join("ordo/briefs/foreman-queue-one.md")).unwrap_or_default().contains("SECOND_BRIEF"));
    let _ = Command::new("kill").args(["-TERM", &registry(&state)["foreman-queue-one"]["pid"].as_u64().unwrap().to_string()]).stderr(Stdio::null()).status();
}

#[test]
fn report_validation_rotation_and_stage() {
    let dir = scratch("report");
    let state = dir.join("state");
    let start = ordo(&state, &["start", "worker", "rep-one"], Some(&brief("BODY")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let bad = ordo(&state, &["report", "worker", "rep-one"],
        Some("summary: first\nstatus: done\n"), None);
    assert_eq!(bad.status.code(), Some(2));
    assert!(text(&bad).contains("first non-empty line must start with status:"));
    let long_status = format!("status: {}\n", "x".repeat(81));
    let bad2 = ordo(&state, &["report", "worker", "rep-one"], Some(&long_status), None);
    assert_eq!(bad2.status.code(), Some(2));
    assert!(text(&bad2).contains("cap 80"));
    let r1 = report("review", "first pass");
    let ok = ordo(&state, &["report", "worker", "rep-one"], Some(&r1), None);
    assert!(ok.status.success(), "{}", text(&ok));
    let out_path = state.join("ordo/out/worker-rep-one.md");
    assert_eq!(fs::read_to_string(&out_path).unwrap(), r1);
    assert_eq!(registry(&state)["worker-rep-one"]["status"], "review");
    assert_eq!(registry(&state)["worker-rep-one"]["stage"], "review");
    let r2 = report("blocked", "needs input");
    let ok2 = ordo(&state, &["report", "worker", "rep-one"], Some(&r2), None);
    assert!(ok2.status.success());
    assert_eq!(fs::read_to_string(state.join("ordo/out/worker-rep-one.prev.md")).unwrap(), r1);
    assert_eq!(registry(&state)["worker-rep-one"]["stage"], "blocked");
    let same = ordo(&state, &["report", "worker", "rep-one"], Some(&r2), None);
    assert!(same.status.success());
    assert!(text(&same).contains("unchanged:"));
    assert_eq!(fs::read_to_string(state.join("ordo/out/worker-rep-one.prev.md")).unwrap(), r1);
    let done = ordo(&state, &["report", "worker", "rep-one"], Some(&report("done", "all green")), None);
    assert!(done.status.success());
    assert_eq!(registry(&state)["worker-rep-one"]["stage"], "done");
}

#[test]
fn verify_acceptance_uses_null_stdin() {
    let state = scratch("verify-stdin").join("state");
    let start = ordo(&state, &["start", "worker", "stdin-one",
        "--acceptance-cmd", "readlink /proc/self/fd/0", "--acceptance-timeout", "10"],
        Some(&brief("STDIN")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let out = ordo(&state, &["verify", "stdin-one"], None, None);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("/dev/null"), "{}", text(&out));
}
