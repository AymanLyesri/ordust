use super::*;
use std::process::Command;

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

#[test]
fn verify_cache_timeout_and_miss() {
    let dir = scratch("verify");
    let state = dir.join("state");
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let start = ordo(&state, &["start", "worker", "ver-one", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "test -f ok.txt && echo CHECK_OK"], Some(&brief("VERIFY")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let first = ordo(&state, &["verify", "ver-one"], None, None);
    assert!(first.status.success(), "{}", text(&first));
    assert!(text(&first).contains("verify: passed") && text(&first).contains("CHECK_OK"));
    let cache = state.join("ordo/verify-cache.json");
    assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(&cache).unwrap()).unwrap().as_object().unwrap().len(), 1);
    let cached = ordo(&state, &["verify", "ver-one"], None, None);
    assert!(cached.status.success());
    assert!(text(&cached).contains("cached pass"));
    assert!(state.join("ordo/logs/verify-ver-one.log").exists());
    fs::write(repo.join("ok.txt"), b"changed\n").unwrap();
    assert!(git(&repo, &["add", "-A"]).status.success());
    assert!(git(&repo, &["commit", "-q", "-m", "change"]).status.success());
    let fresh = ordo(&state, &["verify", "ver-one"], None, None);
    assert!(fresh.status.success());
    assert!(!text(&fresh).contains("cached pass"));
    assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(&cache).unwrap()).unwrap().as_object().unwrap().len(), 2);
    let mut reg = registry(&state);
    reg["worker-ver-one"]["acceptance_cmd"] = serde_json::json!("echo OTHER_CMD");
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let changed_cmd = ordo(&state, &["verify", "ver-one"], None, None);
    assert!(changed_cmd.status.success());
    assert!(!text(&changed_cmd).contains("cached pass") && text(&changed_cmd).contains("OTHER_CMD"));
    let slow = ordo(&state, &["start", "worker", "ver-slow", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "sleep 30", "--acceptance-timeout", "1"], Some(&brief("SLOW")), Some("/bin/true"));
    assert!(slow.status.success(), "{}", text(&slow));
    let t0 = std::time::Instant::now();
    let timed_out = ordo(&state, &["verify", "ver-slow"], None, None);
    assert!(t0.elapsed() < std::time::Duration::from_secs(10));
    assert!(!timed_out.status.success());
    assert!(text(&timed_out).contains("timed out"));
    assert!(fs::read_to_string(state.join("ordo/logs/verify-ver-slow.log")).unwrap_or_default().contains("timed out"));
}

#[test]
fn verify_cache_dirty_tree_miss() {
    let dir = scratch("verify-dirty");
    let state = dir.join("state");
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let start = ordo(&state, &["start", "worker", "dirty-one", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "echo CHECK_DIRTY && test -f ok.txt"], Some(&brief("DIRTY")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    let first = ordo(&state, &["verify", "dirty-one"], None, None);
    assert!(first.status.success());
    assert!(text(&first).contains("verify: passed"));
    let cached = ordo(&state, &["verify", "dirty-one"], None, None);
    assert!(text(&cached).contains("cached pass"));
    fs::write(repo.join("untracked.txt"), b"dirty\n").unwrap();
    let fresh = ordo(&state, &["verify", "dirty-one"], None, None);
    assert!(fresh.status.success(), "{}", text(&fresh));
    assert!(!text(&fresh).contains("cached pass"), "{}", text(&fresh));
    assert!(text(&fresh).contains("CHECK_DIRTY"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn land_fresh_verify_commit_and_clean_head() {
    let dir = scratch("land");
    let state = dir.join("state");
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let start = ordo(&state, &["start", "worker", "land-one", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "echo made > built.txt && test -f ok.txt"], Some(&brief("LAND")), Some("/bin/true"));
    assert!(start.status.success(), "{}", text(&start));
    wait_dead(registry(&state)["worker-land-one"]["pid"].as_u64().unwrap());
    fs::write(repo.join("dirty.txt"), b"dirty\n").unwrap();
    let dirty = ordo(&state, &["land", "land-one"], None, None);
    assert!(!dirty.status.success());
    assert!(text(&dirty).contains("tree is dirty"), "{}", text(&dirty));
    fs::remove_file(repo.join("dirty.txt")).unwrap();
    let landed = ordo(&state, &["land", "land-one", "--commit", "custom land msg"], None, None);
    assert!(landed.status.success(), "{}", text(&landed));
    assert!(text(&landed).contains("landed worker-land-one"));
    assert_eq!(String::from_utf8_lossy(&git(&repo, &["log", "-1", "--pretty=%s"]).stdout).trim(), "custom land msg");
    assert_eq!(registry(&state)["worker-land-one"]["stage"], "shipped");
    let report = format!("status: done\nsummary: shipped\nhead: from-report-trailer\n\nbody\n");
    let rep = ordo(&state, &["report", "worker", "land-one"], Some(&report), None);
    assert!(rep.status.success(), "{}", text(&rep));
    let mut reg = registry(&state);
    reg["worker-land-one"]["acceptance_cmd"] = serde_json::json!("echo two > built2.txt");
    reg["worker-land-one"]["stage"] = "working".into();
    fs::write(state.join("ordo/registry.json"), serde_json::to_string_pretty(&reg).unwrap()).unwrap();
    let landed2 = ordo(&state, &["land", "land-one"], None, None);
    assert!(landed2.status.success(), "{}", text(&landed2));
    assert_eq!(String::from_utf8_lossy(&git(&repo, &["log", "-1", "--pretty=%s"]).stdout).trim(), "from-report-trailer");
    let head = String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"]).stdout).trim().to_string();
    let clean = ordo(&state, &["land", "land-one"], None, None);
    assert!(clean.status.success(), "{}", text(&clean));
    assert!(text(&clean).contains(&format!("landed worker-land-one in {} (from-report-trailer)", &head[..7])), "{}", text(&clean));
    assert_eq!(String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"]).stdout).trim(), head);
    let subjects = String::from_utf8_lossy(&git(&repo, &["log", "--pretty=%s"]).stdout).to_string();
    assert_eq!(subjects.lines().collect::<Vec<_>>(), vec!["from-report-trailer", "custom land msg", "init"]);
    assert_eq!(registry(&state)["worker-land-one"]["stage"], "shipped");
    let again = ordo(&state, &["land", "land-one", "--commit", "ignored"], None, None);
    assert!(again.status.success(), "{}", text(&again));
    assert!(text(&again).contains("(from-report-trailer)"), "{}", text(&again));
    assert_eq!(String::from_utf8_lossy(&git(&repo, &["rev-parse", "HEAD"]).stdout).trim(), head);
    assert_eq!(registry(&state)["worker-land-one"]["stage"], "shipped");
}

#[test]
fn state_dir_before_subcommand_and_working_land_refusal() {
    let dir = scratch("flags");
    let state = dir.join("state");
    let mut cmd = Command::new(bin());
    cmd.args(["ordo", "--state-dir", state.to_str().unwrap(), "status", "--json"])
        .env("ORDUST_STATE_DIR", &dir.join("wrong"))
        .env("ORDUST_CONFIG", state.join("no-config.json"));
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
    assert!(!state.join("wrong").exists());
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let release = dir.join("release");
    let script = fake_agent(&dir, &format!(
        "#!/bin/bash\ncat >/dev/null\nwhile [ ! -f '{}' ]; do sleep 0.05; done\n", release.display()));
    let start = ordo(&state, &["start", "worker", "busy-one", "--worktree", repo.to_str().unwrap(),
        "--acceptance-cmd", "true"], Some(&brief("BUSY")), Some(script.to_str().unwrap()));
    assert!(start.status.success(), "{}", text(&start));
    let pid = registry(&state)["worker-busy-one"]["pid"].as_u64().unwrap();
    let refused = ordo(&state, &["land", "busy-one"], None, None);
    assert!(!refused.status.success());
    assert!(text(&refused).contains("working or blocked"));
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
    let retired = ordo(&state, &["retire", "busy-one"], None, None);
    assert!(retired.status.success());
    fs::write(&release, b"go").unwrap();
    wait_dead(pid);
}
