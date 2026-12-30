#[path = "evolve_cli_ipc.rs"]
mod ipc;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from("/tmp/ordust-evolve-cli")
        .join(format!("{}-{}-{}", name, std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sessions")).unwrap();
    dir
}

fn cli(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ordust"))
        .args(args)
        .env("ORDUST_CONFIG", dir.join("missing-config.json"))
        .env("ORDUST_STATE_DIR", dir)
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENAI_BASE_URL")
        .env_remove("ORDUST_MODEL")
        .env_remove("ORDUST_PROVIDER")
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn fixture(dir: &Path) {
    let state = ordust::State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace {
            id: "w1".into(), name: "proj".into(), path: dir.display().to_string(),
            system_prompt: None
        }],
        agents: vec![ordust::Agent {
            id: "a1".into(), name: "root".into(), parent_id: None, workspace: "w1".into(),
            cwd: dir.display().to_string(), status: "working".into(),
            session_file: dir.join("sessions/a1.jsonl").display().to_string(),
            created: 10, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
            pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0,
            cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false, ..Default::default()
        }], ..Default::default()
    };
    ordust::save_state(dir, &state).unwrap();
    let history = vec![
        json!({"role": "user", "content": "first"}),
        json!({"role": "assistant", "content": "reply one"}),
    ];
    fs::write(dir.join("sessions/a1.jsonl"), format!("{}\n{}\n", serde_json::to_string(&history).unwrap(), "corrupt-line")).unwrap();
    let archived = vec![json!({"role": "user", "content": "older"})];
    fs::write(dir.join("sessions/a1-1.jsonl"), format!("{}\n", serde_json::to_string(&archived).unwrap())).unwrap();
}

#[test]
fn read_commands_work_without_config_and_never_mutate_state() {
    let dir = scratch("read");
    fixture(&dir);
    let raw = fs::read_to_string(dir.join("state.json")).unwrap();
    let before: Vec<_> = fs::read_dir(dir.join("sessions")).unwrap().map(|e| e.unwrap().file_name()).collect();

    let (ok, out, err) = cli(&dir, &["--state-dir", dir.to_str().unwrap(), "sessions", "--json"]);
    assert!(ok, "{} {}", out, err);
    let sessions: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(sessions.as_array().unwrap().len(), 2);
    assert!(err.contains("corrupt line"), "{}", err);

    for args in [
        vec!["sessions", "--agent", "a1", "--json"],
        vec!["messages", "a1", "--limit", "1", "--json"],
        vec!["workspaces", "--json"],
        vec!["agents", "--json"],
        vec!["info", "--json"],
        vec!["profiles", "--json"],
    ] {
        let mut full = vec!["--state-dir", dir.to_str().unwrap()];
        full.extend(args.iter().copied());
        let (ok, out, err) = cli(&dir, &full);
        assert!(ok, "command {:?}: {} {}", args, out, err);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert!(!parsed.is_null(), "{:?}", args);
        if args[0] == "messages" {
            assert_eq!(parsed.as_array().unwrap().len(), 1);
            assert_eq!(parsed[0]["content"], "reply one");
        }
        if args[0] == "info" {
            assert_eq!(parsed["source_dir"], env!("CARGO_MANIFEST_DIR"));
            assert_eq!(parsed["version"], env!("CARGO_PKG_VERSION"));
            assert_eq!(parsed["state_dir"], dir.display().to_string());
            assert_eq!(parsed["config_readable"], false);
            assert_eq!(parsed["instance"], Value::Null);
            assert!(parsed["examples"].as_array().unwrap().len() > 5);
            assert_eq!(parsed["core_sources"]["ORCHESTRATION.md"], "assets/ORCHESTRATION.md");
            assert_eq!(parsed["skill_source"], "assets/ORDUST.md");
        }
        if args[0] == "profiles" {
            assert_eq!(parsed.as_array().unwrap().len(), 7);
            assert!(parsed[0]["description"].as_str().is_some());
            assert_eq!(parsed[0]["source"], "assets/agents/angel.md");
            assert!(parsed[0]["skills"].as_array().is_some());
        }
        let mut after = vec![args[0], "--state-dir", dir.to_str().unwrap()];
        after.extend(args[1..].iter().copied());
        let (ok2, out2, _) = cli(&dir, &after);
        assert!(ok2 && out2 == out, "state-dir placement mismatch for {:?}", args);
    }
    assert_eq!(fs::read_to_string(dir.join("state.json")).unwrap(), raw);
    let after: Vec<_> = fs::read_dir(dir.join("sessions")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(before, after);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn read_commands_do_not_quarantine_corrupt_state() {
    let dir = scratch("corrupt");
    fs::write(dir.join("state.json"), "{not json").unwrap();
    let (ok, out, err) = cli(&dir, &["sessions", "--json", "--state-dir", dir.to_str().unwrap()]);
    assert!(ok, "{} {}", out, err);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), json!([]));
    assert!(err.contains("warning"));
    assert_eq!(fs::read_to_string(dir.join("state.json")).unwrap(), "{not json");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fallback_writes_edit_state_and_send_requires_live_gui() {
    let dir = scratch("write");
    fixture(&dir);
    let mut state = ordust::load_state(&dir).unwrap();
    state.agents[0].status = "idle".into();
    ordust::save_state(&dir, &state).unwrap();
    let state_arg = dir.to_str().unwrap();
    let (ok, out, err) = cli(&dir, &["send", "a1", "hello"]);
    assert!(!ok && err.contains("send requires a running ordust GUI"), "{} {}", out, err);

    let (ok, out, err) = cli(&dir, &["profile", "a1", "worker"]);
    assert!(ok, "{} {}", out, err);
    assert!(out.contains("worker"));
    let state = ordust::load_state(&dir).unwrap();
    assert_eq!(state.agents[0].profile, "worker");

    let (ok, _, err) = cli(&dir, &["profile", "a1", "bogus"]);
    assert!(!ok && err.contains("unknown profile"), "{}", err);
    let (ok, out, _) = cli(&dir, &["profile", "a1"]);
    assert!(ok && out.contains("worker"), "{}", out);

    let (ok, out, err) = cli(&dir, &["model", "a1", "custom-model"]);
    assert!(ok, "{} {}", out, err);
    assert_eq!(ordust::load_state(&dir).unwrap().agents[0].model.as_deref(), Some("custom-model"));
    let (ok, _, err) = cli(&dir, &["model", "a1", "default"]);
    assert!(ok, "{}", err);
    assert_eq!(ordust::load_state(&dir).unwrap().agents[0].model, None);

    let target = dir.join("extra-ws");
    let (ok, out, err) = cli(&dir, &["--state-dir", state_arg, "workspace", "add", target.to_str().unwrap(), "--name", "Extra"]);
    assert!(ok, "{} {}", out, err);
    let state = ordust::load_state(&dir).unwrap();
    assert_eq!(state.workspaces.len(), 2);
    let new_ws = state.workspaces.iter().find(|w| w.name == "Extra").unwrap();
    assert_eq!(new_ws.path, target.display().to_string());
    let (ok, out, err) = cli(&dir, &["workspace", "rename", &new_ws.id, "Renamed"]);
    assert!(ok && out.contains("Renamed"), "{} {}", out, err);
    assert_eq!(ordust::load_state(&dir).unwrap().workspaces[1].name, "Renamed");
    let (ok, _, err) = cli(&dir, &["workspace", "remove", &new_ws.id]);
    assert!(!ok && err.contains("attached agent"), "{}", err);
    let (ok, _, err) = cli(&dir, &["workspace", "remove", "w1"]);
    assert!(!ok && err.contains("attached agent"), "{}", err);

    let (ok, out, err) = cli(&dir, &["session", "new", "a1"]);
    assert!(ok, "{} {}", out, err);
    assert!(out.contains("a1-1.jsonl") || out.contains("archived"), "{}", out);
    assert!(dir.join("sessions/a1-1.jsonl").exists());
    let archived = "a1-2.jsonl";
    fs::copy(dir.join("sessions/a1-1.jsonl"), dir.join("sessions").join(archived)).unwrap();
    let (ok, out, err) = cli(&dir, &["session", "use", "a1", archived]);
    assert!(ok, "{} {}", out, err);
    assert!(ordust::load_state(&dir).unwrap().agents[0].session_file.ends_with(archived));
    let (ok, out, err) = cli(&dir, &["session", "rename", "a1", archived, "renamed"]);
    assert!(ok, "{} {}", out, err);
    assert!(dir.join("sessions/a1-renamed.jsonl").exists());
    let (ok, _, err) = cli(&dir, &["session", "delete", "a1", "a1-1.jsonl"]);
    assert!(ok, "{}", err);
    assert!(!dir.join("sessions/a1-1.jsonl").exists());
    let (ok, _, err) = cli(&dir, &["session", "delete", "a1", "a1-renamed.jsonl"]);
    assert!(!ok && err.contains("cannot delete active session"), "{}", err);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_file_operations_reject_path_traversal() {
    let dir = scratch("traversal");
    fixture(&dir);
    let mut state = ordust::load_state(&dir).unwrap();
    state.agents[0].status = "idle".into();
    ordust::save_state(&dir, &state).unwrap();
    let state_arg = dir.to_str().unwrap();
    let original = fs::read_to_string(dir.join("state.json")).unwrap();
    for bad in ["../state.json", "/etc/passwd", "a1/../state.json", "..\\state.json", "sessions/a1-1.jsonl"] {
        for args in [
            vec!["session", "use", "a1", bad],
            vec!["session", "rename", "a1", bad, "renamed"],
            vec!["session", "delete", "a1", bad],
        ] {
            let (ok, out, err) = cli(&dir, &args);
            assert!(!ok, "traversal {:?} should fail: {} {}", args, out, err);
        }
    }
    assert_eq!(fs::read_to_string(dir.join("state.json")).unwrap(), original);
    assert!(dir.join("sessions/a1-1.jsonl").exists());

    let mut escaped = ordust::load_state(&dir).unwrap();
    escaped.agents[0].session_file = dir.join("state.json").display().to_string();
    ordust::save_state(&dir, &escaped).unwrap();
    let escaped_original = fs::read_to_string(dir.join("state.json")).unwrap();
    for args in [vec!["session", "new", "a1"], vec!["session", "delete", "a1", "a1-1.jsonl"]] {
        let mut full = vec!["--state-dir", state_arg];
        full.extend(args.iter().copied());
        let (ok, out, err) = cli(&dir, &full);
        assert!(!ok, "escaped session_file {:?} should fail: {} {}", args, out, err);
    }
    assert_eq!(fs::read_to_string(dir.join("state.json")).unwrap(), escaped_original);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn state_dir_before_ordo_dispatches_to_ordo_cli() {
    let dir = scratch("ordo-prefix");
    let state_arg = dir.to_str().unwrap();
    let (ok, out, err) = cli(&dir, &["--state-dir", state_arg, "ordo", "agent", "list", "--json"]);
    assert!(ok, "{} {}", out, err);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), json!([]));
    let (ok, out, err) = cli(&dir, &["--state-dir", state_arg, "ordo", "--help"]);
    assert!(ok, "{} {}", out, err);
    assert!(out.contains("usage: ordo") && out.contains("agent list [--json]"), "{}", out);
    let inline = format!("--state-dir={}", state_arg);
    let (ok, out, err) = cli(&dir, &[inline.as_str(), "ordo", "agent", "list", "--json"]);
    assert!(ok && out.trim() == "[]", "{} {}", out, err);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn help_lists_introspection_and_control_commands() {
    let out = Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for token in [
        "ordust sessions", "ordust messages", "ordust workspaces", "ordust agents",
        "ordust info", "ordust profiles", "ordust send", "ordust profile",
        "ordust model", "ordust workspace", "ordust session",
    ] {
        assert!(text.contains(token), "missing {} in help: {}", token, text);
    }
}
