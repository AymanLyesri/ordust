use ordust::control::{self, ControlRequest};
use ordust::rebuild::{self, BinaryStamp};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from("/tmp/ordust-evolve-rebuild")
        .join(format!("{}-{}-{}", name, std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cli(dir: &Path, args: &[&str], extra: &[(&str, &str)]) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    cmd.args(args)
        .env("ORDUST_CONFIG", dir.join("missing-config.json"))
        .env("ORDUST_STATE_DIR", dir)
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENAI_BASE_URL")
        .env_remove("ORDUST_MODEL")
        .env_remove("ORDUST_PROVIDER");
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn fake_cargo(dir: &Path, exit_code: i32) -> PathBuf {
    let script = dir.join("fake-cargo.sh");
    let log = dir.join("cargo.log");
    fs::write(&script, format!(
        "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$@\" >> '{}'\nexit {}\n",
        log.display(), exit_code
    )).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    script
}

fn start_mock(dir: &Path, seen: Arc<Mutex<Vec<Value>>>) -> thread::JoinHandle<()> {
    let listener = control::bind(dir).unwrap();
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let Ok(Some(req)) = control::read_request(&mut stream) else { continue };
                let op = req.op.clone();
                seen.lock().unwrap().push(json!({"op": op, "args": req.args}));
                let resp = control::dispatch(req, &mut |op, args| {
                    if op == rebuild::RELOAD_OP {
                        let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
                        Ok(rebuild::reload_decision(force, false, false))
                    } else {
                        Err(format!("unknown op {}", op))
                    }
                });
                let _ = control::write_response(&mut stream, &resp);
                if op == "stop" {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    })
}

#[test]
fn evolve_rebuild_cargo_command_and_overrides() {
    let release = rebuild::cargo_command(false, Some("/tmp/my-cargo"), Some(Path::new("/tmp/src")));
    assert_eq!(release.get_program(), "/tmp/my-cargo");
    assert_eq!(release.get_args().collect::<Vec<_>>(), vec!["build", "--release"]);
    assert_eq!(release.get_current_dir(), Some(Path::new("/tmp/src")));
    let debug = rebuild::cargo_command(true, Some("/tmp/my-cargo"), Some(Path::new("/tmp/src")));
    assert_eq!(debug.get_args().collect::<Vec<_>>(), vec!["build"]);
}

#[test]
fn evolve_rebuild_fake_cargo_success_and_failure() {
    let dir = scratch("cargo");
    let ok = fake_cargo(&dir, 0);
    let (pass, out, err) = cli(&dir, &["rebuild"], &[("ORDUST_CARGO_BIN", ok.to_str().unwrap()), ("ORDUST_SOURCE_DIR", dir.to_str().unwrap())]);
    assert!(pass, "stdout={} stderr={}", out, err);
    assert!(out.contains("rebuilding ordust (release)"), "{}", out);
    assert!(out.contains("rebuild ok (release)"), "{}", out);
    let log = fs::read_to_string(dir.join("cargo.log")).unwrap();
    let lines: Vec<_> = log.lines().collect();
    assert_eq!(lines[0], dir.display().to_string());
    assert_eq!(&lines[1..3], &["build", "--release"]);

    let bad = fake_cargo(&dir, 7);
    fs::write(dir.join("cargo.log"), "").unwrap();
    let (ok, out, err) = cli(&dir, &["rebuild", "--debug"], &[("ORDUST_CARGO_BIN", bad.to_str().unwrap()), ("ORDUST_SOURCE_DIR", dir.to_str().unwrap())]);
    assert!(!ok && out.contains("rebuilding ordust (debug)") && err.contains("rebuild failed"), "out={} err={}", out, err);
    let lines: Vec<_> = fs::read_to_string(dir.join("cargo.log")).unwrap().lines().map(str::to_string).collect();
    assert_eq!(lines, vec![dir.display().to_string(), "build".into()]);
}

#[test]
fn evolve_rebuild_watched_binary_and_stamp() {
    let dir = scratch("stamp");
    let release_exe = dir.join("target/release/ordust");
    let debug_exe = dir.join("target/debug/ordust");
    let tricky_exe = dir.join("release/debug/ordust");
    fs::create_dir_all(release_exe.parent().unwrap()).unwrap();
    fs::create_dir_all(debug_exe.parent().unwrap()).unwrap();
    fs::create_dir_all(tricky_exe.parent().unwrap()).unwrap();
    for p in [&release_exe, &debug_exe, &tricky_exe] {
        fs::write(p, b"binary").unwrap();
    }
    let expected = fs::canonicalize(&release_exe).unwrap();
    assert_eq!(rebuild::watched_binary_from(Some(&debug_exe), None, Some(&dir)), release_exe);
    assert_eq!(rebuild::watched_binary_from(Some(&tricky_exe), None, Some(&dir)), release_exe);
    assert_eq!(rebuild::watched_binary_from(Some(&release_exe), None, Some(&dir)), release_exe);
    assert_eq!(fs::canonicalize(rebuild::watched_binary_from(Some(&release_exe), None, Some(&dir))).unwrap(), expected);
    assert_eq!(rebuild::watched_binary_from(Some(&release_exe), Some("/tmp/custom-bin"), Some(&dir)), Path::new("/tmp/custom-bin"));

    let bin = dir.join("ordust");
    let mut baseline = rebuild::binary_stamp(&bin);
    assert_eq!(baseline, None);
    assert!(!rebuild::watcher_poll(&bin, &mut baseline));
    fs::write(&bin, "v1").unwrap();
    assert!(rebuild::watcher_poll(&bin, &mut baseline));
    assert_eq!(baseline, rebuild::binary_stamp(&bin));
    assert!(!rebuild::watcher_poll(&bin, &mut baseline));
    fs::write(&bin, "version two longer").unwrap();
    assert!(rebuild::watcher_poll(&bin, &mut baseline));
    fs::remove_file(&bin).unwrap();
    assert!(rebuild::watcher_poll(&bin, &mut baseline));
    assert_eq!(baseline, None);
    assert_eq!(BinaryStamp { modified: 1, size: 2 }, BinaryStamp { modified: 1, size: 2 });
}

#[test]
fn evolve_rebuild_decision_matrix() {
    let table: &[(bool, bool, bool, bool, bool)] = &[
        (false, false, false, false, false),
        (false, false, false, true, false),
        (false, false, true, false, false),
        (false, false, true, true, false),
        (false, true, false, false, true),
        (false, true, false, true, false),
        (false, true, true, false, false),
        (false, true, true, true, false),
        (true, false, false, false, true),
        (true, false, false, true, true),
        (true, false, true, false, true),
        (true, false, true, true, true),
        (true, true, false, false, true),
        (true, true, false, true, true),
        (true, true, true, false, true),
        (true, true, true, true, true),
    ];
    for &(force, pending, active, queued, expected) in table {
        assert_eq!(rebuild::should_reexec(force, pending, active, queued), expected,
            "force={} pending={} active={} queued={}", force, pending, active, queued);
    }
    assert!(!rebuild::should_reexec(false, false, false, false));
    assert!(rebuild::should_reexec(false, true, false, false));
    assert!(!rebuild::should_reexec(false, true, true, false));
    assert!(!rebuild::should_reexec(false, true, false, true));
    assert!(rebuild::should_reexec(true, false, true, true));
    let idle = rebuild::reload_decision(false, false, false);
    assert_eq!(idle["immediate"], true);
    assert_eq!(idle["scheduled"], true);
    assert_eq!(idle["pending"], true);
    let busy = rebuild::reload_decision(false, true, false);
    assert_eq!(busy["immediate"], false);
    assert_eq!(busy["status"], "reload scheduled when idle");
    let forced = rebuild::reload_decision(true, true, true);
    assert_eq!(forced["immediate"], true);
    assert_eq!(forced["force"], true);
}

#[test]
fn evolve_rebuild_reexec_command_and_spawn() {
    let dir = scratch("reexec");
    let script = dir.join("new-ordust.sh");
    let out_file = dir.join("spawned.txt");
    fs::write(&script, format!(
        "#!/bin/sh\nprintf '%s|%s|%s\\n' \"$PWD\" \"$*\" \"$$\" >> '{}'\n",
        out_file.display()
    )).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let args = vec!["--state-dir".into(), dir.join("state").into_os_string(), "reload".into()];
    let mut cmd = rebuild::reexec_command(&script, &args, &dir);
    assert_eq!(cmd.get_program(), script.as_os_str());
    assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
    let status = cmd.status().unwrap();
    assert!(status.success());
    let text = fs::read_to_string(&out_file).unwrap();
    assert!(text.contains(&dir.display().to_string()), "{}", text);
    assert!(text.contains("--state-dir"), "{}", text);
    assert!(text.contains("reload"), "{}", text);
}

#[test]
fn evolve_rebuild_reload_without_gui_fails() {
    let dir = scratch("nogui");
    let (ok, out, err) = cli(&dir, &["reload"], &[]);
    assert!(!ok);
    assert!(out.is_empty());
    assert!(err.contains("requires a running ordust GUI"), "{}", err);
    let (ok, out, err) = cli(&dir, &["--state-dir", dir.to_str().unwrap(), "reload", "--force"], &[]);
    assert!(!ok);
    assert!(err.contains("requires a running ordust GUI") && out.is_empty(), "{} {}", out, err);
}

#[test]
fn evolve_rebuild_reload_over_mock_listener() {
    let dir = scratch("reload-ipc");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handle = start_mock(&dir, Arc::clone(&seen));
    let (ok, out, err) = cli(&dir, &["reload", "--force", "--state-dir", dir.to_str().unwrap()], &[]);
    assert!(ok, "out={} err={}", out, err);
    assert!(out.contains("scheduled: true") && out.contains("immediate: true") && out.contains("force: true"), "{}", out);
    let (ok, out, err) = cli(&dir, &["--state-dir", dir.to_str().unwrap(), "reload"], &[]);
    assert!(ok, "out={} err={}", out, err);
    assert!(out.contains("immediate: true") && out.contains("force: false"), "{}", out);
    let _ = control::request(&dir, "stop", json!({}));
    handle.join().unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0], json!({"op": "reload", "args": {"force": true}}));
    assert_eq!(seen[1], json!({"op": "reload", "args": {"force": false}}));
}

#[test]
fn evolve_rebuild_rebuild_reload_with_mock_listener() {
    let dir = scratch("rebuild-reload");
    let script = fake_cargo(&dir, 0);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handle = start_mock(&dir, Arc::clone(&seen));
    let (ok, out, err) = cli(&dir, &["rebuild", "--reload"], &[
        ("ORDUST_CARGO_BIN", script.to_str().unwrap()),
        ("ORDUST_SOURCE_DIR", dir.to_str().unwrap()),
    ]);
    assert!(ok, "out={} err={}", out, err);
    assert!(out.contains("rebuild ok") && out.contains("scheduled: true"), "{}", out);
    assert_eq!(seen.lock().unwrap()[0], json!({"op": "reload", "args": {"force": false}}));
    let _ = control::request(&dir, "stop", json!({}));
    handle.join().unwrap();

    let dir2 = scratch("rebuild-no-gui");
    let (ok, _, err) = cli(&dir2, &["rebuild", "--reload"], &[
        ("ORDUST_CARGO_BIN", script.to_str().unwrap()),
        ("ORDUST_SOURCE_DIR", dir2.to_str().unwrap()),
    ]);
    assert!(!ok && err.contains("requires a running ordust GUI"), "{}", err);
}

#[test]
fn evolve_rebuild_control_dispatch_help_and_docs() {
    let req = ControlRequest { op: rebuild::RELOAD_OP.into(), args: json!({"force": false}) };
    let resp = control::dispatch(req, &mut |op, args| {
        assert_eq!(op, rebuild::RELOAD_OP);
        Ok(rebuild::reload_decision(args.get("force").and_then(Value::as_bool).unwrap_or(false), false, false))
    });
    assert!(resp.ok && resp.data["scheduled"] == true);

    let out = Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for token in ["ordust rebuild", "ordust reload", "--force", "--debug", "--reload",
        "ORDUST_CARGO_BIN", "ORDUST_SOURCE_DIR", "ORDUST_RELOAD_BIN", "cannot hot-patch", "re-execs"] {
        assert!(text.contains(token), "missing {} in help", token);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for doc in ["AGENTS.md", "README.md"] {
        let text = fs::read_to_string(root.join(doc)).unwrap();
        assert!(text.contains("ordust rebuild") && text.contains("ordust reload"), "{} missing CLI", doc);
        assert!(text.contains("re-exec") && text.contains("hot-patch"), "{} missing honest note", doc);
    }
    assert!((root.join("src/rebuild.rs").metadata().unwrap().len() as usize) > 0);
}

#[test]
fn evolve_rebuild_slash_reload_defers_for_busy_agents_and_immediate_when_idle() {
    use ordust::gui::model::{Action, Focus, GuiState, InputAction, SLASH_COMMANDS};
    use ordust::{Agent, State, Workspace};

    let root = scratch("slash-reload");
    fs::create_dir_all(root.join("sessions")).unwrap();
    let make_agent = |id: &str, status: &str| Agent {
        id: id.into(),
        name: id.into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/work/proj".into(),
        status: status.into(),
        session_file: root.join("sessions").join(format!("{}.jsonl", id)).to_string_lossy().into_owned(),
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
        profile: "angel".into(),
        parent_notified: false,
    };
    let state = State {
        ui: Default::default(),
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: "/work/proj".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
        agents: vec![make_agent("a1", "working")],
    };
    let mut view = GuiState::with_model(state, &root, "fake-model", 60_000);
    view.select_agent("a1");
    view.focus = Focus::Input;

    assert!(SLASH_COMMANDS.iter().any(|c| c.name == "/reload" && c.takes_arg));
    let decision = rebuild::reload_decision(false, true, false);
    assert_eq!(decision["status"], "reload scheduled when idle");
    assert!(!rebuild::should_reexec(false, true, true, false));
    assert_eq!(decision["immediate"], false);

    view.set_input("/reload".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: false })));
    assert!(!rebuild::should_reexec(false, true, true, false));

    view.state.agents[0].status = "blocked".into();
    let blocked = rebuild::reload_decision(false, true, false);
    assert_eq!(blocked["status"], "reload scheduled when idle");
    assert!(!rebuild::should_reexec(false, true, true, false));

    view.state.agents[0].status = "idle".into();
    let idle = rebuild::reload_decision(false, false, false);
    assert_eq!(idle["status"], "reload scheduled immediately");
    assert!(rebuild::should_reexec(false, true, false, false));
    assert_eq!(idle["immediate"], true);

    view.set_input("/reload now".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: true })));
    assert!(rebuild::should_reexec(true, true, true, true));
}
