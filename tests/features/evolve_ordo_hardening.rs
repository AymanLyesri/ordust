use super::{bin, fake_agent, ordo, registry, report, scratch, text, wait_dead};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn parallel_ordo(state: &Path, agent_bin: &str, jobs: &[(Vec<String>, Option<String>)]) -> Vec<Output> {
    let mut children = Vec::new();
    for (args, stdin) in jobs {
        let mut cmd = Command::new(bin());
        cmd.arg("ordo").args(args).arg("--state-dir").arg(state)
            .env("ORDUST_STATE_DIR", state)
            .env("ORDUST_CONFIG", state.join("no-config.json"))
            .env("ORDUST_ORDO_AGENT_BIN", agent_bin)
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(body) = stdin {
            child.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
        }
        children.push(child);
    }
    children.into_iter().map(|c| c.wait_with_output().unwrap()).collect()
}

fn agent_body(calls: &Path, release: &Path) -> String {
    format!("#!/bin/bash\nprintf 'call\\n' >> '{}'\ncat >/dev/null\nwhile [ ! -f '{}' ]; do sleep 0.05; done\n",
        calls.display(), release.display())
}

fn git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git").args(args).current_dir(dir)
        .env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output().unwrap()
}

fn init_repo(dir: &Path) {
    assert!(git(dir, &["init", "-q"]).status.success());
    fs::write(dir.join("ok.txt"), b"ok\n").unwrap();
    assert!(git(dir, &["add", "-A"]).status.success());
    assert!(git(dir, &["commit", "-q", "-m", "init"]).status.success());
}

fn plain_brief(marker: &str) -> String {
    format!("lands: worktree /tmp/x branch feat\nseam-owner: foreman\n\n## Decisions\n{}\n", marker)
}

fn worker_brief(marker: &str) -> String {
    format!("{}\n## Verifiable check\n```bash\ncargo test --test features evolve_ordo\n```\n", plain_brief(marker))
}

#[test]
fn parallel_start_dispatch_report_status_no_lost_records() {
    let dir = scratch("parallel");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &agent_body(&calls, &release));
    let jobs: Vec<(Vec<String>, Option<String>)> = (0..6)
        .map(|i| {
            let slug = format!("par-{}", i);
            (vec!["start".into(), "worker".into(), slug, "--task".into(), "parallel".into()],
             Some(worker_brief(&format!("PAR{}", i))))
        })
        .collect();
    let outs = parallel_ordo(&state, script.to_str().unwrap(), &jobs);
    for out in &outs {
        assert!(out.status.success(), "{}", text(out));
    }
    let reg = registry(&state);
    assert_eq!(reg.as_object().unwrap().len(), 6, "{}", reg);
    for i in 0..6 {
        assert_eq!(reg[&format!("worker-par-{}", i)]["status"], "working");
        assert!(reg[&format!("worker-par-{}", i)]["pid"].as_u64().unwrap() > 0);
    }
    let rep_jobs: Vec<(Vec<String>, Option<String>)> = (0..6)
        .map(|i| {
            let slug = format!("par-{}", i);
            (vec!["report".into(), "worker".into(), slug],
             Some(report("done", &format!("finished {}", i))))
        })
        .collect();
    for out in parallel_ordo(&state, script.to_str().unwrap(), &rep_jobs) {
        assert!(out.status.success(), "{}", text(&out));
    }
    let status = ordo(&state, &["status", "--json"], None, Some(script.to_str().unwrap()));
    assert!(status.status.success(), "{}", text(&status));
    assert_eq!(registry(&state).as_object().unwrap().len(), 6);
    for i in 0..6 {
        assert_eq!(registry(&state)[&format!("worker-par-{}", i)]["stage"], "done");
    }
    for rec in registry(&state).as_object().unwrap().values() {
        let pid = rec["pid"].as_u64();
        if let Some(pid) = pid {
            let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
        }
    }
    fs::write(&release, b"go").unwrap();
    for rec in registry(&state).as_object().unwrap().values() {
        if let Some(pid) = rec["pid"].as_u64() { wait_dead(pid); }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parallel_dispatch_promotes_pending_once() {
    let dir = scratch("parallel-queue");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &agent_body(&calls, &release));
    let first = ordo(&state, &["start", "worker", "pq-one"], Some(&worker_brief("FIRST")), Some(script.to_str().unwrap()));
    assert!(first.status.success(), "{}", text(&first));
    let first_pid = registry(&state)["worker-pq-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if calls.exists() { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let jobs: Vec<(Vec<String>, Option<String>)> = (0..4)
        .map(|i| (vec!["dispatch".into(), "worker".into(), "pq-one".into()], Some(worker_brief(&format!("QUEUE{}", i)))))
        .collect();
    for out in parallel_ordo(&state, script.to_str().unwrap(), &jobs) {
        assert!(out.status.success(), "{}", text(&out));
    }
    let pending_dir = state.join("ordo/pending");
    let pending_paths: Vec<PathBuf> = fs::read_dir(&pending_dir).unwrap()
        .map(|e| e.unwrap().path()).collect();
    assert_eq!(pending_paths.len(), 4, "all queued briefs must be persisted");
    let bodies: Vec<String> = pending_paths.iter()
        .map(|p| fs::read_to_string(p).unwrap()).collect();
    for i in 0..4 {
        assert!(bodies.iter().any(|b| b.contains(&format!("QUEUE{}", i))),
            "queued brief QUEUE{} was clobbered: {:?}", i, bodies);
    }
    assert_eq!(bodies.iter().filter(|b| b.contains("QUEUE")).count(), 4);
    let _ = Command::new("kill").args(["-TERM", &first_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(first_pid);
    let status_jobs: Vec<(Vec<String>, Option<String>)> = (0..3)
        .map(|_| (vec!["status".into()], None))
        .collect();
    let outs = parallel_ordo(&state, script.to_str().unwrap(), &status_jobs);
    for out in &outs { assert!(out.status.success(), "{}", text(out)); }
    let promoted: Vec<u64> = outs.iter()
        .filter_map(|o| String::from_utf8_lossy(&o.stdout).lines()
            .find(|l| l.starts_with("promoted: "))
            .and_then(|l| l.split_whitespace().last().and_then(|s| s.parse().ok())))
        .collect();
    assert_eq!(promoted.len(), 1, "promotion must happen exactly once: {:?}", outs.iter().map(text).collect::<Vec<_>>());
    assert_eq!(registry(&state).as_object().unwrap().len(), 1);
    let pid = registry(&state)["worker-pq-one"]["pid"].as_u64().unwrap();
    assert!(registry(&state)["worker-pq-one"]["pending"].is_null());
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    fs::write(&release, b"go").unwrap();
    wait_dead(pid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_verify_cache_writes_keep_all_entries() {
    let dir = scratch("cache-race");
    let state = dir.join("state");
    let mut repos = Vec::new();
    for i in 0..4 {
        let repo = dir.join(format!("repo-{}", i));
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);
        let out = ordo(&state, &["start", "worker", &format!("cache-{}", i),
            "--worktree", repo.to_str().unwrap(), "--acceptance-cmd", "echo PASS"],
            Some(&worker_brief("CACHE")), Some("/bin/true"));
        assert!(out.status.success(), "{}", text(&out));
        repos.push(repo);
    }
    let jobs: Vec<(Vec<String>, Option<String>)> = (0..4)
        .map(|i| (vec!["verify".into(), format!("cache-{}", i)], None))
        .collect();
    for out in parallel_ordo(&state, "/bin/true", &jobs) {
        assert!(out.status.success(), "{}", text(&out));
    }
    let cache_path = state.join("ordo/verify-cache.json");
    let cache: serde_json::Value = serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    assert_eq!(cache.as_object().unwrap().len(), 4, "{}", cache);
    let perms = fs::metadata(&cache_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(perms & 0o077, 0, "verify cache must not be world-readable: {:o}", perms);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn crash_restart_stale_pid_and_pending_promotion() {
    let dir = scratch("crash-restart");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &agent_body(&calls, &release));
    let start = ordo(&state, &["start", "worker", "dead-one"], Some(&worker_brief("DEAD")), Some(script.to_str().unwrap()));
    assert!(start.status.success(), "{}", text(&start));
    let pid = registry(&state)["worker-dead-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if calls.exists() { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let queued = ordo(&state, &["dispatch", "worker", "dead-one"], Some(&worker_brief("RESUME")), Some(script.to_str().unwrap()));
    assert!(queued.status.success(), "{}", text(&queued));
    assert!(registry(&state)["worker-dead-one"]["pending"].is_string());
    let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(pid);
    let status = ordo(&state, &["status"], None, Some(script.to_str().unwrap()));
    assert!(status.status.success(), "{}", text(&status));
    assert!(text(&status).contains("promoted: worker-dead-one"), "{}", text(&status));
    assert!(registry(&state)["worker-dead-one"]["pending"].is_null());
    assert!(fs::read_to_string(state.join("ordo/briefs/worker-dead-one.md")).unwrap().contains("RESUME"));
    let new_pid = registry(&state)["worker-dead-one"]["pid"].as_u64().unwrap();
    assert_ne!(new_pid, pid);
    let _ = Command::new("kill").args(["-TERM", &new_pid.to_string()]).stderr(Stdio::null()).status();
    fs::write(&release, b"go").unwrap();
    wait_dead(new_pid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stale_pid_reuse_cannot_keep_record_busy_or_kill_foreign() {
    let dir = scratch("pid-reuse");
    let state = dir.join("state");
    let foreign_script = fake_agent(&dir, "#!/bin/bash\nexec sleep 2\n");
    let mut foreign = Command::new(&foreign_script).spawn().unwrap();
    let foreign_pid = foreign.id();
    let agent_script = fake_agent(&dir, "#!/bin/bash\ncat >/dev/null\nexec sleep 2\n");
    let started = ordo(&state, &["start", "worker", "reuse-one"], Some(&worker_brief("REUSE")), Some(agent_script.to_str().unwrap()));
    assert!(started.status.success(), "{}", text(&started));
    let real_pid = registry(&state)["worker-reuse-one"]["pid"].as_u64().unwrap();
    let _ = Command::new("kill").args(["-TERM", &real_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(real_pid);
    let mut reg = registry(&state);
    reg["worker-reuse-one"]["pid"] = serde_json::json!(foreign_pid);
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let retired = ordo(&state, &["retire", "reuse-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    assert!(ordust::orchestration::registry::pid_alive(foreign_pid), "foreign pid must survive retire");
    let _ = Command::new("kill").args(["-TERM", &foreign_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(foreign_pid as u64);
    let mut reg = registry(&state);
    reg["worker-reuse-one"]["pid"] = serde_json::json!(foreign_pid);
    reg["worker-reuse-one"]["status"] = serde_json::json!("working");
    reg["worker-reuse-one"]["stage"] = serde_json::json!("working");
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let status = ordo(&state, &["status"], None, None);
    assert!(status.status.success(), "{}", text(&status));
    let reg = registry(&state);
    assert!(reg["worker-reuse-one"]["pid"].is_null(), "reused pid must be cleared");
    assert_eq!(reg["worker-reuse-one"]["status"], "idle", "stale working record must become idle");
    let mut reg = reg;
    reg["worker-reuse-one"]["status"] = serde_json::json!("done");
    reg["worker-reuse-one"]["pid"] = serde_json::json!(foreign_pid);
    reg["worker-reuse-one"]["acceptance_cmd"] = serde_json::json!("true");
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let verified = ordo(&state, &["verify", "reuse-one"], None, None);
    assert!(verified.status.success(), "{}", text(&verified));
    assert!(registry(&state)["worker-reuse-one"]["pid"].is_null(),
        "stale pid on done record must be cleared on disk");
    let _ = foreign.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_pending_writes_never_collide() {
    let dir = scratch("pending-unique");
    let state = dir.join("state");
    let root = std::sync::Arc::new(state.clone());
    let handles: Vec<_> = (0..16).map(|i| {
        let root = root.clone();
        std::thread::spawn(move || {
            let paths = ordust::orchestration::OrdoPaths::new(&root);
            let body = format!("lands: worktree /tmp/x branch feat\nseam-owner: foreman\n\nUNIQUE{};\n## Verifiable check\n```bash\ntrue\n```\n", i);
            ordust::orchestration::brief::write_pending(&paths, "worker-slice", &body).unwrap()
        })
    }).collect();
    let paths: Vec<PathBuf> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let unique: std::collections::BTreeSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), 16, "pending filenames must be unique: {:?}", paths);
    let bodies: Vec<String> = paths.iter().map(|p| fs::read_to_string(p).unwrap()).collect();
    for i in 0..16 {
        assert_eq!(bodies.iter().filter(|b| b.contains(&format!("UNIQUE{};", i))).count(), 1);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_promotion_keeps_pending_until_bin_fixed() {
    let dir = scratch("promo-fail");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &agent_body(&calls, &release));
    let first = ordo(&state, &["start", "worker", "pf-one"], Some(&worker_brief("FIRST")),
        Some(script.to_str().unwrap()));
    assert!(first.status.success(), "{}", text(&first));
    let first_pid = registry(&state)["worker-pf-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if calls.exists() { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let queued = ordo(&state, &["dispatch", "worker", "pf-one"], Some(&worker_brief("RECOVER_ME")),
        Some(script.to_str().unwrap()));
    assert!(queued.status.success(), "{}", text(&queued));
    let _ = Command::new("kill").args(["-TERM", &first_pid.to_string()]).stderr(Stdio::null()).status();
    wait_dead(first_pid);
    let bad_bin = dir.join("missing-agent-bin");
    let failed = ordo(&state, &["status"], None, Some(bad_bin.to_str().unwrap()));
    assert!(!failed.status.success(), "{}", text(&failed));
    let reg = registry(&state);
    let pending = reg["worker-pf-one"]["pending"].as_str()
        .expect("pending brief must survive a failed spawn");
    assert!(fs::read_to_string(pending).unwrap_or_default().contains("RECOVER_ME"));
    assert_eq!(reg["worker-pf-one"]["status"], "idle");
    assert!(reg["worker-pf-one"]["pid"].is_null());
    let status = ordo(&state, &["status"], None, Some(script.to_str().unwrap()));
    assert!(status.status.success(), "{}", text(&status));
    assert_eq!(text(&status).matches("promoted: worker-pf-one").count(), 1, "{}", text(&status));
    let reg = registry(&state);
    assert!(reg["worker-pf-one"]["pending"].is_null());
    let pid = reg["worker-pf-one"]["pid"].as_u64().unwrap();
    assert!(fs::read_to_string(state.join("ordo/briefs/worker-pf-one.md")).unwrap().contains("RECOVER_ME"));
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    fs::write(&release, b"go").unwrap();
    wait_dead(pid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn land_with_precommit_hook_invoking_ordo_status() {
    let dir = scratch("land-hook");
    let state = dir.join("state");
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let hook_log = dir.join("hook.log");
    let hook = repo.join(".git/hooks/pre-commit");
    fs::write(&hook, format!("#!/bin/bash\ntimeout 5 '{}' ordo status --state-dir '{}' >> '{}' 2>&1\n",
        bin(), state.display(), hook_log.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let start = ordo(&state, &["start", "worker", "hook-one", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "echo made > built.txt"], Some(&worker_brief("HOOK")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let landed = Command::new("timeout").args(["15", bin()])
        .args(["ordo", "land", "hook-one", "--state-dir", state.to_str().unwrap()])
        .env("ORDUST_STATE_DIR", &state)
        .env("ORDUST_CONFIG", state.join("no-config.json"))
        .env("GIT_AUTHOR_NAME", "test").env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test").env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output().unwrap();
    assert!(landed.status.success(), "land must not deadlock with ordo status hook: {}", text(&landed));
    assert_eq!(registry(&state)["worker-hook-one"]["stage"], "shipped");
    let hook_out = fs::read_to_string(&hook_log).unwrap_or_default();
    assert!(hook_out.contains("worker-hook-one"), "pre-commit hook ran ordo status: {}", hook_out);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn malformed_registry_is_quarantined_and_unknown_records_refused() {
    let dir = scratch("malformed");
    let state = dir.join("state");
    fs::create_dir_all(state.join("ordo")).unwrap();
    fs::write(state.join("ordo/registry.json"), b"{not json").unwrap();
    let status = ordo(&state, &["status", "--json"], None, None);
    assert!(status.status.success(), "{}", text(&status));
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "{}");
    assert_eq!(fs::read_dir(state.join("ordo")).unwrap()
        .filter(|e| e.as_ref().ok().is_some_and(|e| e.file_name().to_string_lossy().starts_with("registry.json.corrupt."))).count(), 1);
    let bad_report = ordo(&state, &["report", "worker", "ghost"], Some(&report("done", "nope")), None);
    assert!(!bad_report.status.success(), "{}", text(&bad_report));
    assert!(!state.join("ordo/out/worker-ghost.md").exists());
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "{}");
    let bad_land = ordo(&state, &["land", "ghost"], None, None);
    assert!(!bad_land.status.success(), "{}", text(&bad_land));
    let bad_verify = ordo(&state, &["verify", "ghost"], None, None);
    assert!(!bad_verify.status.success(), "{}", text(&bad_verify));
    let start = ordo(&state, &["start", "worker", "fresh-one"], Some(&worker_brief("FRESH")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    assert_eq!(registry(&state).as_object().unwrap().len(), 1);
    let perms = fs::metadata(state.join("ordo/registry.json")).unwrap().permissions().mode() & 0o777;
    assert_eq!(perms & 0o077, 0, "registry must not be world-readable: {:o}", perms);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn report_validation_edge_cases() {
    let dir = scratch("report-edge");
    let state = dir.join("state");
    let start = ordo(&state, &["start", "worker", "edge-one"], Some(&worker_brief("EDGE")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let cases: &[(&str, &str)] = &[
        ("missing summary", "status: done\n"),
        ("empty summary", "status: done\nsummary:   \n"),
        ("duplicate status", "status: done\nsummary: ok\nstatus: blocked\n"),
        ("out of order", "summary: ok\nstatus: done\n"),
        ("over cap", "status: done\nsummary: ok\nlog: /tmp/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"),
        ("bad status value", "status: flying\nsummary: ok\n"),
        ("malformed line", "status: done\nsummary: ok\nnot a header line\n"),
    ];
    for (name, body) in cases {
        let out = ordo(&state, &["report", "worker", "edge-one"], Some(body), None);
        assert_eq!(out.status.code(), Some(2), "{}: {}", name, text(&out));
    }
    let lead = ordo(&state, &["report", "worker", "edge-one"], Some("\nstatus: done\nsummary: ok\n"), None);
    assert!(lead.status.success(), "{}", text(&lead));
    let injected = "status: done\nsummary: ok\nhead: deadbeef\n\n## Body\nstatus: blocked\nsummary: fake\n";
    let out = ordo(&state, &["report", "worker", "edge-one"], Some(injected), None);
    assert!(out.status.success(), "{}", text(&out));
    let hdrs = ordust::orchestration::report::headers(injected);
    assert_eq!(hdrs.get("status").map(String::as_str), Some("done"));
    assert_eq!(registry(&state)["worker-edge-one"]["status"], "done");
    let extra = "status: review\nverdict: pass\nsummary: ok\nhead: abc1234\n\nbody\n";
    let out = ordo(&state, &["report", "worker", "edge-one"], Some(extra), None);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(ordust::orchestration::report::headers(extra).get("verdict").map(String::as_str), Some("pass"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn brief_worker_role_gate_and_unsafe_paths() {
    let dir = scratch("brief-gate");
    let state = dir.join("state");
    let no_check = ordo(&state, &["start", "worker", "no-check"], Some(&plain_brief("PLAIN")), Some("/bin/true"));
    assert!(!no_check.status.success(), "{}", text(&no_check));
    assert!(text(&no_check).contains("Verifiable check"), "{}", text(&no_check));
    assert!(fs::read_to_string(state.join("ordo/registry.json")).unwrap_or_default().is_empty()
        || serde_json::from_str::<serde_json::Value>(&fs::read_to_string(state.join("ordo/registry.json")).unwrap())
            .unwrap().get("worker-no-check").is_none());
    let empty_check = ordo(&state, &["start", "worker", "empty-check"],
        Some(&format!("{}\n## Verifiable check\n```bash\n```\n", plain_brief("PLAIN"))), Some("/bin/true"));
    assert!(!empty_check.status.success(), "{}", text(&empty_check));
    let empty_header = ordo(&state, &["start", "worker", "empty-header"],
        Some("lands:   \nseam-owner: foreman\n"), Some("/bin/true"));
    assert!(!empty_header.status.success(), "{}", text(&empty_header));
    let non_worker = ordo(&state, &["start", "scout", "plain-scout"], Some(&plain_brief("SCOUT")), Some("/bin/true"));
    assert!(non_worker.status.success(), "{}", text(&non_worker));
    let good = ordo(&state, &["start", "worker", "with-check"], Some(&worker_brief("GOOD")), Some("/bin/true"));
    assert!(good.status.success(), "{}", text(&good));
    let queued_bad = ordo(&state, &["dispatch", "worker", "with-check"], Some(&plain_brief("PLAIN")), Some("/bin/true"));
    assert!(!queued_bad.status.success(), "{}", text(&queued_bad));
    let bad_worktree = ordo(&state, &["start", "worker", "bad-wt", "--worktree", "/tmp/ordust-harden-missing-worktree"],
        Some(&worker_brief("BADWT")), Some("/bin/true"));
    assert!(!bad_worktree.status.success(), "{}", text(&bad_worktree));
    assert!(text(&bad_worktree).contains("does not exist"), "{}", text(&bad_worktree));
    assert!(registry(&state).get("worker-bad-wt").is_none());
    let traversal = ordo(&state, &["start", "worker", "trav-wt", "--worktree", "../etc"],
        Some(&worker_brief("TRAV")), Some("/bin/true"));
    assert!(!traversal.status.success(), "{}", text(&traversal));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn spawn_process_cleanup_on_retire() {
    let dir = scratch("cleanup");
    let state = dir.join("state");
    let calls = dir.join("calls.txt");
    let release = dir.join("release");
    let script = fake_agent(&dir, &agent_body(&calls, &release));
    let started = ordo(&state, &["start", "worker", "clean-one"], Some(&worker_brief("CLEAN")), Some(script.to_str().unwrap()));
    assert!(started.status.success(), "{}", text(&started));
    let pid = registry(&state)["worker-clean-one"]["pid"].as_u64().unwrap();
    for _ in 0..50 {
        if calls.exists() { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let retired = ordo(&state, &["retire", "clean-one"], None, None);
    assert!(retired.status.success(), "{}", text(&retired));
    wait_dead(pid);
    assert_eq!(registry(&state)["worker-clean-one"]["stage"], "retired");
    assert!(registry(&state)["worker-clean-one"]["pid"].is_null());
    let report_path: PathBuf = state.join("ordo/out/worker-clean-one.md");
    assert!(!report_path.exists());
    let _ = fs::remove_dir_all(&dir);
}
