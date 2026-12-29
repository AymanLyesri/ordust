use crate::common;
use common::*;
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::gui::model::{format_tree_row, status_bar_text, Action, GuiState, InputAction, KeyInput};
use ordust::{reconcile_stale_status, PermissionMode, PendingApproval};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;

fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

fn cfg(url: &str, mode: PermissionMode) -> Config {
    let mut c = config(url, 60_000);
    c.permission_mode = mode;
    c
}

fn tool(index: usize, id: &str, name: &str, args: &Value, finish: Option<&str>) -> String {
    tool_frame(index, Some(id), Some(name), Some(&args.to_string()), finish)
}

fn wait_until<F: Fn() -> bool>(cond: F) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for condition");
}

fn start(sb: &Sandbox, server: &FakeServer, mode: PermissionMode) -> (Engine, Receiver<(String, EngineEvent)>) {
    let state = state_with(&sb.root, &sb.state);
    save_state(&sb.state, &state).unwrap();
    Engine::new(cfg(&server.url, mode), state, sb.state.clone())
}

#[test]
fn yolo_allows_bash_and_write_without_approval() {
    let sb = sandbox("perm-yolo");
    let file = sb.root.join("yolo.txt");
    let marker = sb.root.join("ran");
    let write_args = json!({"path": file.display().to_string(), "content": "ok"});
    let bash_args = json!({"command": format!("touch {}", marker.display())});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "write", &write_args, None), tool(1, "c2", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("YOLO DONE", Some("stop"))]),
    ]);
    let (engine, rx) = start(&sb, &server, PermissionMode::Yolo);
    assert!(engine.submit("a1", "run").unwrap());
    wait_until(|| !engine.is_active("a1"));
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "done");
    assert_eq!(fs::read_to_string(&file).unwrap(), "ok");
    assert!(marker.exists());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].pending_approval, None);
    assert_eq!(engine.approve("a1", true), Err("agent a1 is not waiting for approval".into()));
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e, EngineEvent::ToolResult { name, result } if name == "bash" && result.contains("exit code: 0"))));
    let vals: Vec<Value> = server.stream_requests()[1]["messages"].as_array().unwrap().iter().cloned().collect();
    assert_no_orphans(&vals);
}

#[test]
fn auto_allows_inside_cwd_and_approve_executes_bash() {
    let sb = sandbox("perm-auto-allow");
    let file = sb.root.join("inside.txt");
    let write_args = json!({"path": file.display().to_string(), "content": "inside"});
    let read_args = json!({"path": file.display().to_string()});
    let bash_args = json!({"command": "echo approved-ran"});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "write", &write_args, Some("tool_calls"))]),
        Reply::sse(&[tool(0, "c2", "read", &read_args, None), tool(1, "c3", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("AUTO DONE", Some("stop"))]),
    ]);
    let (engine, rx) = start(&sb, &server, PermissionMode::Auto);
    assert!(engine.submit("a1", "run").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "blocked");
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].pending_approval.as_ref().map(|a| a.tool.as_str()), Some("bash"));
    assert!(saved.agents[0].pending_approval.as_ref().unwrap().summary.contains("approved-ran"));
    assert_eq!(saved.agents[0].pending_question, None);
    assert!(engine.is_active("a1"));
    assert_eq!(engine.reply("a1", "yes"), Err("agent a1 is not waiting for a reply".into()));
    assert_eq!(engine.submit("a1", "extra"), Err("approval pending for agent a1 (use approve)".into()));
    assert!(engine.approve("a1", true).unwrap());
    wait_until(|| !engine.is_active("a1"));
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "done");
    assert_eq!(load_state(&sb.state).unwrap().agents[0].pending_approval, None);
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "bash" && result.contains("approved-ran"))), "{:?}", events);
    assert_eq!(server.stream_requests().len(), 3, "events {:?}", events);
    let vals: Vec<Value> = server.stream_requests()[2]["messages"].as_array().unwrap().iter().cloned().collect();
    assert_no_orphans(&vals);
}

#[test]
fn auto_deny_and_write_outside_cwd_requires_approval() {
    let sb = sandbox("perm-auto-deny");
    let outside = sb.root.parent().unwrap().join(format!("outside-{}.txt", std::process::id()));
    let _ = fs::remove_file(&outside);
    let marker = sb.root.join("should-not-exist");
    let bash_args = json!({"command": format!("touch {}", marker.display())});
    let outside_args = json!({"path": outside.display().to_string(), "content": "out"});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[tool(0, "c2", "write", &outside_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("DENIED DONE", Some("stop"))]),
    ]);
    let (engine, rx) = start(&sb, &server, PermissionMode::Auto);
    assert!(engine.submit("a1", "run").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "blocked");
    assert!(engine.approve("a1", false).unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "blocked"
        && load_state(&sb.state).unwrap().agents[0].pending_approval.as_ref().is_some_and(|a| a.tool == "write"));
    assert!(!marker.exists());
    assert!(engine.approve("a1", true).unwrap());
    wait_until(|| !engine.is_active("a1"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "out");
    let _ = fs::remove_file(&outside);
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "bash" && result == "denied by user")), "{:?}", events);
    assert_eq!(server.stream_requests().len(), 3, "events {:?}", events);
    let vals: Vec<Value> = server.stream_requests()[2]["messages"].as_array().unwrap().iter().cloned().collect();
    assert_no_orphans(&vals);
}

#[test]
fn strict_allows_read_and_requires_approval_for_write_and_bash() {
    let sb = sandbox("perm-strict");
    let file = sb.root.join("existing.txt");
    fs::write(&file, "contents").unwrap();
    let read_args = json!({"path": file.display().to_string()});
    let write_args = json!({"path": sb.root.join("new.txt").display().to_string(), "content": "new"});
    let bash_args = json!({"command": "echo strict"});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "read", &read_args, None), tool(1, "c2", "write", &write_args, Some("tool_calls"))]),
        Reply::sse(&[tool(0, "c3", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("STRICT DONE", Some("stop"))]),
    ]);
    let (engine, rx) = start(&sb, &server, PermissionMode::Strict);
    assert!(engine.submit("a1", "run").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "blocked");
    assert_eq!(load_state(&sb.state).unwrap().agents[0].pending_approval.as_ref().unwrap().tool, "write");
    assert!(!sb.root.join("new.txt").exists());
    assert!(engine.approve("a1", false).unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].pending_approval.as_ref().is_some_and(|a| a.tool == "bash"));
    assert!(engine.approve("a1", true).unwrap());
    wait_until(|| !engine.is_active("a1"));
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "read" && result.contains("contents"))));
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "write" && result == "denied by user")));
    assert!(events.iter().any(|(_, e)| matches!(e,
        EngineEvent::ToolResult { name, result } if name == "bash" && result.contains("strict"))));
    assert!(!sb.root.join("new.txt").exists());
}

#[test]
fn headless_auto_and_strict_deny_needing_approval() {
    let bash_args = json!({"command": "echo nope"});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("HEADLESS AUTO", Some("stop"))]),
        Reply::sse(&[tool(0, "c2", "write", &json!({"path": "note.txt", "content": "x"}), Some("tool_calls"))]),
        Reply::sse(&[text_frame("HEADLESS STRICT", Some("stop"))]),
    ]);
    let (ok, out, err) = run_cli(&server.url, &["--permission-mode", "auto"], "go");
    assert!(ok, "stderr: {}", err);
    assert_eq!(out, "HEADLESS AUTO");
    let (ok, out, err) = run_cli(&server.url, &["--permission-mode=strict"], "go");
    assert!(ok, "stderr: {}", err);
    assert_eq!(out, "HEADLESS STRICT");
    let reqs = server.stream_requests();
    let tool_msg = |idx: usize| -> String {
        reqs[idx]["messages"].as_array().unwrap().iter()
            .find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap().to_string()
    };
    assert_eq!(tool_msg(1), "approval required (permission_mode=auto) and no interactive user");
    assert_eq!(tool_msg(3), "approval required (permission_mode=strict) and no interactive user");
    for idx in [1, 3] {
        let vals: Vec<Value> = reqs[idx]["messages"].as_array().unwrap().iter().cloned().collect();
        assert_no_orphans(&vals);
    }
}

#[test]
fn cancel_while_waiting_approval_releases_denied_without_orphan() {
    let sb = sandbox("perm-cancel");
    let bash_args = json!({"command": "sleep 30"});
    let server = FakeServer::start(vec![
        Reply::sse(&[tool(0, "c1", "bash", &bash_args, Some("tool_calls"))]),
        Reply::sse(&[text_frame("FRESH TURN", Some("stop"))]),
    ]);
    let (engine, rx) = start(&sb, &server, PermissionMode::Auto);
    assert!(engine.submit("a1", "run").unwrap());
    wait_until(|| load_state(&sb.state).unwrap().agents[0].status == "blocked");
    assert!(engine.cancel("a1").unwrap());
    wait_until(|| !engine.is_active("a1"));
    let saved = load_state(&sb.state).unwrap();
    assert_eq!(saved.agents[0].status, "idle");
    assert_eq!(saved.agents[0].pending_approval, None);
    assert_eq!(engine.approve("a1", true), Err("agent a1 is not waiting for approval".into()));
    let events: Vec<(String, EngineEvent)> = rx.try_iter().collect();
    assert!(events.iter().any(|(_, e)| matches!(e, EngineEvent::Error(err) if err == ordust::CANCELLED)));
    let history = load_session_history(&sb.state, "a1");
    let vals: Vec<Value> = serde_json::to_value(&history).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
    assert!(engine.submit("a1", "again").unwrap());
    wait_until(|| !engine.is_active("a1"));
    assert_eq!(load_state(&sb.state).unwrap().agents[0].status, "done");
}

#[test]
fn reconcile_repairs_blocked_approval_and_orphan_tool_call() {
    let sb = sandbox("perm-reconcile");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "blocked".into();
    state.agents[0].pending_approval = Some(PendingApproval { tool: "bash".into(), summary: "{\"command\":\"rm x\"}".into() });
    save_state(&sb.state, &state).unwrap();
    let history = vec![
        msg("user", Some("do it")),
        Message {
            role: "assistant".into(),
            content: None,
            tool_calls: Some(vec![ordust::ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: ordust::FunctionCall { name: "bash".into(), arguments: "{\"command\":\"rm x\"}".into() },
            }]),
            tool_call_id: None,
            name: None,
            reasoning: None, images: None,
        },
    ];
    fs::create_dir_all(sb.state.join("sessions")).unwrap();
    fs::write(sb.state.join("sessions/a1.jsonl"), serde_json::to_string(&history).unwrap() + "\n").unwrap();
    let reconciled = reconcile_stale_status(&sb.state).unwrap();
    assert_eq!(reconciled.agents[0].status, "idle");
    assert_eq!(reconciled.agents[0].pending_approval, None);
    let repaired = load_session_history(&sb.state, "a1");
    assert_eq!(repaired.len(), 3);
    assert_eq!(repaired[2].tool_call_id.as_deref(), Some("c1"));
    let vals: Vec<Value> = serde_json::to_value(&repaired).unwrap().as_array().unwrap().clone();
    assert_no_orphans(&vals);
}

#[test]
fn gui_model_surfaces_approval_and_maps_y_n_actions() {
    let sb = sandbox("perm-gui");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "blocked".into();
    state.agents[0].pending_approval = Some(PendingApproval { tool: "bash".into(), summary: "{\"command\":\"rm -rf tmp\"}".into() });
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 400);
    let bar = status_bar_text(&view);
    assert!(bar.contains("approval pending"), "{}", bar);
    assert!(bar.contains("bash"), "{}", bar);
    let row = format_tree_row(&view.rows[1], 0);
    assert!(row.contains("needs you") && row.contains("approval"), "{}", row);
    let key = |k: &str| KeyInput { key: k.into(), control: false, alt: false, shift: false };
    assert_eq!(view.handle_key(key("y")), Action::Approve { agent_id: "a1".into(), allow: true });
    assert_eq!(view.handle_key(key("n")), Action::Approve { agent_id: "a1".into(), allow: false });
    view.set_input("y".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Approve { agent_id: "a1".into(), allow: true }));
    view.set_input("do something else".into());
    assert_eq!(view.handle_input_enter(), None);
    view.set_input("".into());
    assert_eq!(view.handle_key(key("escape")), Action::Cancel { agent_id: "a1".into() });
}

#[test]
fn config_permission_mode_precedence_and_validation() {
    let sb = sandbox("perm-config");
    let cfg = sb.root.join("config.json");
    fs::write(&cfg, json!({"api_key": "k", "model": "m", "permission_mode": "auto"}).to_string()).unwrap();
    let env = env_map(&[
        ("ORDUST_CONFIG", cfg.display().to_string().as_str()),
        ("HOME", sb.root.display().to_string().as_str()),
    ]);
    assert_eq!(resolve(CliOverrides::default(), &env).unwrap().config.permission_mode, PermissionMode::Auto);
    let mut strict_env = env.clone();
    strict_env.insert("ORDUST_PERMISSION_MODE".into(), "strict".into());
    assert_eq!(resolve(CliOverrides::default(), &strict_env).unwrap().config.permission_mode, PermissionMode::Strict);
    let (mut overrides, _) = parse_args(["--permission-mode", "yolo"].into_iter().map(str::to_string), false).unwrap();
    assert_eq!(resolve(overrides.clone(), &strict_env).unwrap().config.permission_mode, PermissionMode::Yolo);
    overrides.permission_mode = Some("nope".into());
    let err = resolve(overrides, &env).unwrap_err();
    assert!(err.contains("--permission-mode") && err.contains("yolo"), "{}", err);
    let mut bad_env = env.clone();
    bad_env.insert("ORDUST_PERMISSION_MODE".into(), "bogus".into());
    assert!(resolve(CliOverrides::default(), &bad_env).unwrap_err().contains("ORDUST_PERMISSION_MODE"));
    fs::write(&cfg, json!({"api_key": "k", "model": "m", "permission_mode": "bogus"}).to_string()).unwrap();
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("permission_mode") && err.contains("config.json"), "{}", err);
    assert!(ordust::config::USAGE.contains("--permission-mode"));
    let mut empty = HashMap::new();
    empty.insert("HOME".into(), sb.root.display().to_string());
    empty.insert("ORDUST_CONFIG".into(), sb.root.join("missing.json").display().to_string());
    empty.insert("OPENAI_API_KEY".into(), "k".into());
    empty.insert("ORDUST_MODEL".into(), "m".into());
    assert_eq!(resolve(CliOverrides::default(), &empty).unwrap().config.permission_mode, PermissionMode::Yolo);
    let _ = PathBuf::from(&cfg);
}
