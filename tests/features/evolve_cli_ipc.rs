use crate::common::{config, sse_response, text_frame, FakeServer, Reply};
use ordust::control::{self, ControlRequest, ControlResponse};
use ordust::{Engine, State, Workspace};
use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from("/tmp/ordust-evolve-cli")
        .join(format!("{}-{}-{}", name, std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sessions")).unwrap();
    dir
}

fn state_fixture(dir: &Path) -> State {
    State {
        ui: Default::default(),
        workspaces: vec![Workspace {
            id: "w1".into(), name: "proj".into(), path: dir.display().to_string(),
            system_prompt: None
        }],
        agents: vec![ordust::Agent {
            id: "a1".into(), name: "root".into(), parent_id: None, workspace: "w1".into(),
            cwd: dir.display().to_string(), status: "idle".into(),
            session_file: dir.join("sessions/a1.jsonl").display().to_string(),
            created: 1, prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
            pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0,
            cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false, ..Default::default()
        }], ..Default::default()
    }
}

fn start_mock(dir: &Path, engine: Engine) -> thread::JoinHandle<()> {
    let listener: UnixListener = control::bind(dir).unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = dir.to_path_buf();
    thread::spawn(move || {
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let req = match control::read_request(&mut stream) {
                        Ok(Some(req)) => req,
                        _ => continue,
                    };
                    let shutdown = req.op == "shutdown";
                    let resp = control::dispatch(req, &mut |op, args| {
                        control::engine::handle(&engine, &dir, op, args)
                    });
                    let _ = control::write_response(&mut stream, &resp);
                    if shutdown {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
    })
}

#[test]
fn instance_metadata_bind_and_stale_detection() {
    let dir = scratch("instance");
    let listener = control::bind(&dir).unwrap();
    let info = control::instance_info(&dir).unwrap();
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.socket, control::socket_path(&dir).display().to_string());
    assert!(control::pid_alive(info.pid));
    drop(listener);
    assert!(control::bind(&dir).is_err(), "live instance must prevent second bind");

    let stale = json!({
        "pid": 999999999u32,
        "exe": "/tmp/ordust",
        "args": [],
        "socket": control::socket_path(&dir).display().to_string(),
        "started": 1u64,
    });
    fs::write(control::instance_path(&dir), serde_json::to_string(&stale).unwrap()).unwrap();
    assert!(control::instance_info(&dir).is_none());
    let listener = control::bind(&dir).unwrap();
    assert_eq!(control::instance_info(&dir).unwrap().pid, std::process::id());
    control::cleanup(&dir);
    drop(listener);
    assert!(!control::instance_path(&dir).exists());
    assert!(!control::socket_path(&dir).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn request_response_protocol_and_handler_dispatch() {
    let (mut a, mut b) = UnixStream::pair().unwrap();
    let req = ControlRequest { op: "ping".into(), args: json!({}) };
    a.write_all(format!("{}\n", serde_json::to_string(&req).unwrap()).as_bytes()).unwrap();
    let got = control::read_request(&mut b).unwrap().unwrap();
    assert_eq!(got.op, "ping");
    let resp = control::dispatch(got, &mut |op, _| Err(format!("unknown control op: {}", op)));
    assert!(resp.ok);
    control::write_response(&mut b, &resp).unwrap();
    let line = {
        let mut text = String::new();
        BufReader::new(&mut a).read_line(&mut text).unwrap();
        text
    };
    let parsed: ControlResponse = serde_json::from_str(&line).unwrap();
    assert!(parsed.ok && parsed.data["pong"] == true);

    let bad = control::dispatch(ControlRequest { op: "reload".into(), args: json!({}) },
        &mut |op, _| Err(format!("unknown control op: {}", op)));
    assert!(!bad.ok && bad.error.contains("reload"));
}

#[test]
fn write_response_bytes_retries_would_block() {
    let (mut writer, mut reader) = UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    reader.set_nonblocking(true).unwrap();
    let resp = ControlResponse { ok: true, data: json!({"blob": "z".repeat(262144)}), error: String::new() };
    let mut data = control::encode_response(&resp).unwrap();
    assert!(!control::write_response_bytes(&mut writer, &mut data).unwrap(),
        "nonblocking write should defer some bytes");
    assert!(!data.is_empty());
    let mut received = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => received.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("read failed: {}", e),
            }
        }
        if control::write_response_bytes(&mut writer, &mut data).unwrap() {
            break;
        }
    }
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => received.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) => panic!("read failed: {}", e),
        }
    }
    let line = String::from_utf8(received).unwrap();
    let parsed: ControlResponse = serde_json::from_str(line.trim_end()).unwrap();
    assert!(parsed.ok && parsed.data["blob"] == "z".repeat(262144));
}

#[test]
fn control_ops_apply_to_engine_and_live_send() {
    let dir = scratch("ipc");
    let server = FakeServer::start(vec![Reply::Raw(sse_response(&[text_frame("live reply", Some("stop"))]))]);
    let (engine, _rx) = Engine::new(config(&server.url, 1000), state_fixture(&dir), dir.clone());
    let handle = start_mock(&dir, engine);

    let pong = control::request(&dir, "ping", json!({})).unwrap();
    assert_eq!(pong["pong"], true);
    let status = control::request(&dir, "status", json!({})).unwrap();
    assert_eq!(status["workspaces"], 1);
    assert_eq!(status["agents"], 1);
    assert_eq!(status["working"], 0);
    assert!(control::request(&dir, "bogus", json!({})).is_err());

    let current = control::request(&dir, "profile", json!({"agent": "a1"})).unwrap();
    assert_eq!(current["profile"], "angel");
    assert!(current["source"].as_str().unwrap().contains("angel.md"));
    assert_eq!(control::request(&dir, "profile", json!({"agent": "a1", "profile": "worker"})).unwrap()["profile"], "worker");
    assert_eq!(ordust::load_state(&dir).unwrap().agents[0].profile, "worker");
    assert!(control::request(&dir, "profile", json!({"agent": "a1", "profile": "invalid"})).is_err());

    assert_eq!(control::request(&dir, "model", json!({"agent": "a1", "model": "new-model"})).unwrap()["model"], "new-model");
    assert_eq!(ordust::load_state(&dir).unwrap().agents[0].model.as_deref(), Some("new-model"));
    assert_eq!(control::request(&dir, "model", json!({"agent": "a1", "model": "default"})).unwrap()["model"], "hy4-flash");

    let added = control::request(&dir, "workspace_add", json!({"path": dir.join("extra").display().to_string(), "name": "Extra"})).unwrap();
    assert_eq!(added["name"], "Extra");
    let ws_id = added["workspace"].as_str().unwrap().to_string();
    assert_eq!(control::request(&dir, "workspace_rename", json!({"id": ws_id, "name": "Renamed"})).unwrap()["name"], "Renamed");
    assert_eq!(control::request(&dir, "workspace_remove", json!({"id": ws_id})).unwrap()["removed"], ws_id);

    let sent = control::request(&dir, "send", json!({"agent": "a1", "prompt": "control hello"})).unwrap();
    assert_eq!(sent["status"], "started");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut done = false;
    while Instant::now() < deadline {
        if ordust::load_state(&dir).unwrap().agents[0].status == "done" {
            done = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(done, "agent did not finish control send");
    let requests = server.requests();
    assert!(requests.iter().any(|r| serde_json::to_string(r).unwrap().contains("control hello")), "{:?}", requests);

    let session = control::request(&dir, "session_new", json!({"agent": "a1"})).unwrap();
    assert_eq!(session["archived"], "a1-1.jsonl");
    assert_eq!(control::request(&dir, "session_rename", json!({"agent": "a1", "session": "a1-1.jsonl", "name": "renamed"})).unwrap()["session"], "a1-renamed.jsonl");
    fs::copy(dir.join("sessions/a1-renamed.jsonl"), dir.join("sessions/a1-extra.jsonl")).unwrap();
    assert_eq!(control::request(&dir, "session_use", json!({"agent": "a1", "session": "a1-renamed.jsonl"})).unwrap()["session"], "a1-renamed.jsonl");
    assert!(control::request(&dir, "session_delete", json!({"agent": "a1", "session": "a1-renamed.jsonl"})).is_err());
    assert_eq!(control::request(&dir, "session_delete", json!({"agent": "a1", "session": "a1-extra.jsonl"})).unwrap()["deleted"], "a1-extra.jsonl");

    let _ = control::request(&dir, "shutdown", json!({}));
    handle.join().unwrap();
    control::cleanup(&dir);
    let _ = fs::remove_dir_all(&dir);
}
