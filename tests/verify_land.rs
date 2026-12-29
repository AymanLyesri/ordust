use crate::common;

use common::{config, sandbox};
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::gui::model::{verify_badge, Action, GuiState, KeyInput, TreeRow};
use ordust::{load_state, save_state, Agent, Config, Engine, State, Workspace};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn shifted(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: true }
}

fn type_text(view: &mut GuiState, text: &str) {
    for c in text.chars() {
        view.handle_key(key(&c.to_string()));
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git_repo(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.name", "test"]);
    git(&dir, &["config", "user.email", "test@example.com"]);
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "init"]);
    dir
}

fn script(path: &Path, body: &str) -> String {
    fs::write(path, format!("#!/bin/sh\n{}\n", body)).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(path, mode).unwrap();
    path.display().to_string()
}

fn state_for(ws: Workspace, state_dir: &Path) -> State {
    let agent = Agent {
        id: "a1".into(), name: "root".into(), parent_id: None, workspace: ws.id.clone(),
        cwd: ws.path.clone(), status: "idle".into(),
        session_file: state_dir.join("sessions/a1.jsonl").to_string_lossy().into_owned(),
        created: 1, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
        pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    };
    State { ui: Default::default(), workspaces: vec![ws], agents: vec![agent]  }
}

fn engine_for(cfg: &Config, state: State, state_dir: &Path) -> (Engine, std::sync::mpsc::Receiver<(String, ordust::EngineEvent)>) {
    Engine::new(cfg.clone(), state, state_dir.to_path_buf())
}

fn workspace_with(repo: &Path, cmd: &str) -> Workspace {
    Workspace { id: "w1".into(), name: "repo".into(), path: repo.display().to_string(),
        system_prompt: None, acceptance_cmd: Some(cmd.into()), verify: None }
}

#[test]
fn verify_runs_in_workspace_cwd_captures_exit_output_and_persists() {
    let sb = sandbox("verify-basic");
    let repo = git_repo(&sb.root, "repo");
    let marker = sb.root.join("cwd.txt");
    let cmd = script(&sb.root.join("pass.sh"), &format!("pwd > '{}'\necho VERIFY_OK\n", marker.display()));
    let ws = workspace_with(&repo, &cmd);
    let (engine, rx) = engine_for(&config("http://127.0.0.1:1", 60_000), state_for(ws, &sb.state), &sb.state);

    let result = engine.verify_workspace("w1", false).unwrap();
    assert_eq!(result.status, "passed");
    assert_eq!(result.exit, Some(0));
    assert!(result.output_tail.contains("VERIFY_OK"), "{}", result.output_tail);
    assert!(!result.head.is_empty());
    assert!(!result.cached);
    assert_eq!(fs::read_to_string(&marker).unwrap().trim(), repo.to_string_lossy());
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.workspaces[0].verify, Some(result));
    assert!(rx.try_iter().any(|(_, ev)| matches!(ev, ordust::EngineEvent::Notice(_))));

    let fail = script(&sb.root.join("fail.sh"), "echo FAIL_DETAIL\nexit 3");
    engine.set_acceptance_cmd("w1", &fail).unwrap();
    let result = engine.verify_workspace("w1", false).unwrap();
    assert_eq!(result.status, "failed");
    assert_eq!(result.exit, Some(3));
    assert!(result.output_tail.contains("FAIL_DETAIL"), "{}", result.output_tail);
    assert_eq!(load_state(&sb.state).unwrap().workspaces[0].verify, Some(result));
    assert!(!engine.verify_workspace("w1", true).unwrap().cached);
    assert_eq!(engine.verify_workspace("w1", false).unwrap().status, "failed");
}

#[test]
fn verify_timeout_kills_process_group() {
    let sb = sandbox("verify-timeout");
    let repo = git_repo(&sb.root, "repo");
    let child_pid = sb.root.join("sleep.pid");
    let cmd = script(&sb.root.join("slow.sh"), &format!("sleep 30 &\nprintf '%s' $! > '{}'\nwait\n", child_pid.display()));
    let ws = workspace_with(&repo, &cmd);
    let mut cfg = config("http://127.0.0.1:1", 60_000);
    cfg.acceptance_timeout_s = 1;
    let (engine, _rx) = engine_for(&cfg, state_for(ws, &sb.state), &sb.state);

    let result = engine.verify_workspace("w1", false).unwrap();
    assert_eq!(result.status, "failed");
    assert_eq!(result.exit, None);
    assert!(result.output_tail.contains("timed out"), "{}", result.output_tail);
    let pid = fs::read_to_string(&child_pid).unwrap().trim().to_string();
    let deadline = common::Instant::now() + common::Duration::from_secs(3);
    let mut alive = true;
    while alive && common::Instant::now() < deadline {
        alive = Command::new("kill").args(["-0", &pid]).output().unwrap().status.success();
        if alive {
            std::thread::sleep(common::Duration::from_millis(30));
        }
    }
    assert!(!alive, "sleep process {} survived timeout", pid);
}

#[test]
fn verify_cache_hits_and_misses() {
    let sb = sandbox("verify-cache");
    let repo = git_repo(&sb.root, "repo");
    let counter = sb.root.join("counter");
    let cmd = script(&sb.root.join("check.sh"), &format!("n=$(cat '{}' 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > '{}'\n", counter.display(), counter.display()));
    let ws = workspace_with(&repo, &cmd);
    let (engine, rx) = engine_for(&config("http://127.0.0.1:1", 60_000), state_for(ws, &sb.state), &sb.state);

    let first = engine.verify_workspace("w1", false).unwrap();
    assert!(!first.cached);
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "1");
    let cached = engine.verify_workspace("w1", false).unwrap();
    assert!(cached.cached);
    assert_eq!(cached.status, "passed");
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "1");
    assert!(rx.try_iter().any(|(_, ev)| matches!(ev, ordust::EngineEvent::Notice(n) if n.contains("cached"))));

    fs::write(repo.join("dirty.txt"), "dirty\n").unwrap();
    assert_eq!(engine.verify_workspace("w1", false).unwrap().status, "passed");
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "2");

    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "second"]);
    engine.verify_workspace("w1", false).unwrap();
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "3");

    let cmd2 = script(&sb.root.join("check2.sh"), &format!("n=$(cat '{}' 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > '{}'\necho extra\n", counter.display(), counter.display()));
    engine.set_acceptance_cmd("w1", &cmd2).unwrap();
    engine.verify_workspace("w1", false).unwrap();
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "4");

    assert!(engine.verify_workspace("w1", true).unwrap().cached == false);
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "5");

    let repo2 = git_repo(&sb.root, "repo2");
    let counter2 = sb.root.join("counter2");
    let cmd_repo2 = script(&sb.root.join("check-r2.sh"), &format!("n=$(cat '{}' 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > '{}'\n", counter2.display(), counter2.display()));
    let mut state = load_state(&sb.state).unwrap();
    state.workspaces.push(Workspace { id: "w2".into(), name: "repo2".into(), path: repo2.display().to_string(),
        system_prompt: None, acceptance_cmd: Some(cmd_repo2.clone()), verify: None });
    state.agents.push(Agent {
        id: "a2".into(), name: "root2".into(), parent_id: None, workspace: "w2".into(),
        cwd: repo2.display().to_string(), status: "idle".into(),
        session_file: sb.state.join("sessions/a2.jsonl").to_string_lossy().into_owned(),
        created: 2, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
        pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    });
    save_state(&sb.state, &state).unwrap();
    let (engine, _) = engine_for(&config("http://127.0.0.1:1", 60_000), load_state(&sb.state).unwrap(), &sb.state);
    assert!(!engine.verify_workspace("w2", false).unwrap().cached);
    assert_eq!(fs::read_to_string(&counter2).unwrap().trim(), "1");
    assert!(engine.verify_workspace("w2", false).unwrap().cached);
    assert_eq!(fs::read_to_string(&counter2).unwrap().trim(), "1");

    let cache = fs::read_to_string(sb.state.join("verify-cache.json")).unwrap();
    assert!(cache.contains("\"w1\"") && cache.contains("\"w2\""), "{}", cache);
}

#[test]
fn land_reruns_acceptance_and_commits() {
    let sb = sandbox("land");
    let repo = git_repo(&sb.root, "repo");
    let counter = sb.root.join("counter");
    let cmd = script(&sb.root.join("check.sh"), &format!("n=$(cat '{}' 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > '{}'\n", counter.display(), counter.display()));
    let (engine, _rx) = engine_for(&config("http://127.0.0.1:1", 60_000), state_for(workspace_with(&repo, &cmd), &sb.state), &sb.state);

    assert!(engine.verify_workspace("w1", false).unwrap().cached == false);
    assert!(engine.verify_workspace("w1", false).unwrap().cached);
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "1");

    fs::write(repo.join("feature.txt"), "new\n").unwrap();
    engine.land_workspace("w1", "ordust: land test").unwrap();
    assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "2");
    assert_eq!(git(&repo, &["log", "-1", "--pretty=%s"]), "ordust: land test");
    let head_before = git(&repo, &["rev-parse", "HEAD"]);

    let err = engine.land_workspace("w1", "ordust: again").unwrap_err();
    assert!(err.contains("nothing to commit"), "{}", err);
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head_before);

    fs::write(repo.join("WIP.txt"), "work\n").unwrap();
    let fail = script(&sb.root.join("fail.sh"), "echo BAD_VERIFY\nexit 2");
    engine.set_acceptance_cmd("w1", &fail).unwrap();
    let err = engine.land_workspace("w1", "ordust: should not commit").unwrap_err();
    assert!(err.contains("acceptance failed"), "{}", err);
    assert_eq!(load_state(&sb.state).unwrap().workspaces[0].verify.as_ref().unwrap().status, "failed");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head_before);
    assert!(repo.join("WIP.txt").exists());

    let plain = sb.root.join("not-a-repo");
    fs::create_dir_all(&plain).unwrap();
    let mut state = load_state(&sb.state).unwrap();
    state.workspaces.push(Workspace { id: "w2".into(), name: "plain".into(), path: plain.display().to_string(),
        system_prompt: None, acceptance_cmd: Some(cmd.clone()), verify: None });
    save_state(&sb.state, &state).unwrap();
    let (engine, _) = engine_for(&config("http://127.0.0.1:1", 60_000), load_state(&sb.state).unwrap(), &sb.state);
    let err = engine.land_workspace("w2", "ordust: nope").unwrap_err();
    assert!(err.contains("not a git repository"), "{}", err);
}

#[test]
fn gui_verify_badge_and_key_mapping() {
    assert_eq!(verify_badge(None), ("—", "muted"));
    assert_eq!(verify_badge(Some(&ordust::VerifyResult {
        cmd: "c".into(), exit: None, status: "running".into(), head: String::new(),
        ts: 0, output_tail: String::new(), cached: false,
    })), ("⟳", "working"));
    assert_eq!(verify_badge(Some(&ordust::VerifyResult {
        cmd: "c".into(), exit: Some(0), status: "passed".into(), head: "h".into(),
        ts: 0, output_tail: String::new(), cached: false,
    })), ("✓", "done"));
    assert_eq!(verify_badge(Some(&ordust::VerifyResult {
        cmd: "c".into(), exit: Some(0), status: "passed".into(), head: "h".into(),
        ts: 0, output_tail: String::new(), cached: true,
    })), ("✓ cached", "done"));
    assert_eq!(verify_badge(Some(&ordust::VerifyResult {
        cmd: "c".into(), exit: Some(1), status: "failed".into(), head: "h".into(),
        ts: 0, output_tail: String::new(), cached: false,
    })), ("✗", "error"));

    let sb = sandbox("gui-verify");
    let repo = git_repo(&sb.root, "repo");
    let ws = Workspace { id: "w1".into(), name: "repo".into(), path: repo.display().to_string(),
        system_prompt: None, acceptance_cmd: Some("echo ok".into()), verify: None };
    let state = state_for(ws, &sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    assert!(matches!(view.rows.first(), Some(TreeRow::Workspace { .. })));

    assert_eq!(view.handle_key(shifted("A")), Action::Redraw);
    assert_eq!(view.input, "echo ok");
    assert!(view.in_input());
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.in_input());

    assert_eq!(view.handle_key(shifted("A")), Action::Redraw);
    view.input.clear();
    type_text(&mut view, "cargo test");
    assert_eq!(view.handle_key(key("enter")), Action::SetAcceptanceCmd {
        workspace_id: "w1".into(), cmd: "cargo test".into(),
    });

    assert_eq!(view.handle_key(key("v")), Action::VerifyWorkspace { workspace_id: "w1".into() });
    assert_eq!(view.handle_key(key("l")), Action::Redraw);
    assert!(view.input.starts_with("ordust: land "));
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert!(!view.in_input());

    assert_eq!(view.handle_key(key("l")), Action::Redraw);
    view.input = "ordust: ship it".into();
    assert_eq!(view.handle_key(key("enter")), Action::LandWorkspace {
        workspace_id: "w1".into(), message: "ordust: ship it".into(),
    });
}

#[test]
fn config_acceptance_timeout_s_parse_and_validate() {
    let sb = sandbox("cfg-acceptance-timeout");
    let cfg_path = sb.root.join("config.json");
    fs::write(&cfg_path, r#"{"api_key":"k","model":"m","acceptance_timeout_s":90}"#).unwrap();
    let mut env = HashMap::new();
    env.insert("HOME".into(), sb.root.display().to_string());
    env.insert("ORDUST_CONFIG".into(), cfg_path.display().to_string());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.acceptance_timeout_s, 90);

    env.insert("ORDUST_ACCEPTANCE_TIMEOUT_S".into(), "42".into());
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.acceptance_timeout_s, 42);
    let (overrides, _) = parse_args(["--acceptance-timeout-s", "7"].into_iter().map(str::to_string), false).unwrap();
    assert_eq!(resolve(overrides, &env).unwrap().config.acceptance_timeout_s, 7);

    env.remove("ORDUST_ACCEPTANCE_TIMEOUT_S");
    fs::write(&cfg_path, r#"{"api_key":"k","model":"m","acceptance_timeout_s":0}"#).unwrap();
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("acceptance_timeout_s"), "{}", err);
    env.insert("ORDUST_ACCEPTANCE_TIMEOUT_S".into(), "nope".into());
    assert!(resolve(CliOverrides::default(), &env).unwrap_err().contains("acceptance_timeout_s"));

    env.remove("ORDUST_ACCEPTANCE_TIMEOUT_S");
    fs::write(&cfg_path, r#"{"api_key":"k","model":"m"}"#).unwrap();
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.acceptance_timeout_s, 600);
}

#[test]
fn old_state_without_verify_fields_loads_unchanged() {
    let sb = sandbox("old-verify-state");
    let raw = serde_json::json!({
        "workspaces": [{"id": "w1", "name": "old", "path": "/tmp/ordust-scratch/old"}],
        "agents": []
    });
    fs::write(sb.state.join("state.json"), raw.to_string()).unwrap();
    let state = load_state(&sb.state).unwrap();
    assert_eq!(state.workspaces[0].acceptance_cmd, None);
    assert_eq!(state.workspaces[0].verify, None);
    assert!(engine_for(&config("http://127.0.0.1:1", 60_000), state, &sb.state).0
        .verify_workspace("w1", false).unwrap_err().contains("no acceptance command set"));
}
