use crate::common;

use common::{assert_no_orphans, msg, runtime, sandbox, sse_frame, state_with, text_frame, tool_frame, FakeServer, Reply, VecSink};
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::{load_state, run_agent_turn, EngineEvent, Message, DEFAULT_MAX_SESSION_TOKENS, DEFAULT_TOOL_OUTPUT_CAP};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

fn run_with_env(url: &str, name: &str, cwd: &Path, home: &Path, state: &Path, extra: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run")
        .arg("--name").arg(name)
        .args(extra)
        .current_dir(cwd)
        .env("HOME", home)
        .env("ORDUST_CONFIG", state.join("no-config.json"))
        .env("ORDUST_STATE_DIR", state)
        .env("OPENAI_BASE_URL", url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn run_extra(url: &str, extra: &[&str]) -> (bool, String, String) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sb = sandbox(&format!("tool-budget-extra-{}", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    run_with_env(url, "root", &sb.root, &sb.root, &sb.state, extra)
}

#[test]
fn bundled_skill_preloading_and_no_legacy_skill_dir_markers() {
    let sb = sandbox("no-skills");
    let cwd = sb.root.join("proj");
    let home = sb.root.join("home");
    let skills = sb.root.join("skills");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(skills.join("orchestration/agents")).unwrap();
    fs::write(skills.join("orchestration/SKILL.md"), "ORCHESTRATION_SKILL_PRELOADED").unwrap();
    fs::create_dir_all(home.join(".agents/skills")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/orchestration/agents")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/ordust")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/custom-skill")).unwrap();
    fs::create_dir_all(home.join(".config/ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/orchestration/SKILL.md"), "ORCHESTRATION_SKILL_OVERRIDE").unwrap();
    fs::write(home.join(".agents/skills/ordust/SKILL.md"), "UNIVERSAL_SKILL_OVERRIDE").unwrap();
    fs::write(home.join(".agents/skills/orchestration/agents/angel.md"),
        "---\ndescription: Angel override\nskills: custom-skill\n---\nLEGACY_ROLE_OVERRIDE").unwrap();
    fs::write(home.join(".agents/skills/custom-skill/SKILL.md"), "CUSTOM_SKILL_OVERRIDE").unwrap();
    fs::write(home.join(".config/ordust/agents/angel.md"),
        "---\ndescription: Angel override\nskills: custom-skill\n---\nHOME_ROLE_OVERRIDE").unwrap();
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (ok, _, stderr) = run_with_env(&server.url, "worker-task", &cwd, &home, &sb.state, &[]);
    assert!(ok, "stderr: {}", stderr);
    let sys = server.stream_requests()[0]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys.contains("## Orchestration\nsource: assets/ORCHESTRATION.md"), "{}", sys);
    assert!(sys.contains("## Skill: ordust\nsource: assets/ORDUST.md"), "{}", sys);
    assert!(sys.contains(&format!("## Role profile: angel (source: {})",
        home.join(".config/ordust/agents/angel.md").display())), "{}", sys);
    assert!(sys.contains("HOME_ROLE_OVERRIDE"), "{}", sys);
    assert!(sys.contains(&format!("## Skill: custom-skill\nsource: {}\nCUSTOM_SKILL_OVERRIDE",
        home.join(".agents/skills/custom-skill/SKILL.md").display())), "{}", sys);
    assert!(!sys.contains("ORCHESTRATION_SKILL_OVERRIDE") && !sys.contains("LEGACY_ROLE_OVERRIDE") && !sys.contains("UNIVERSAL_SKILL_OVERRIDE"), "{}", sys);
    assert!(!sys.contains("ORCHESTRATION_SKILL_PRELOADED"), "{}", sys);
    assert!(!sys.contains("Available skills"), "{}", sys);
    assert!(!sys.contains("Loaded skill"), "{}", sys);
    assert!(!sys.contains("Do NOT search the filesystem"), "{}", sys);
    drop(server);
    let help = std::process::Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(!text.contains("skills_dir") && !text.contains("ORDUST_SKILLS_DIR"), "{}", text);
}

#[test]
fn tool_output_cap_config_default_precedence_and_validation() {
    let sb = sandbox("tool-cap-config");
    let path = sb.state.join("config.json");
    fs::write(&path, r#"{"api_key":"k","model":"m","tool_output_cap":200,"max_session_tokens":5000}"#).unwrap();
    let mut env = HashMap::new();
    env.insert("ORDUST_CONFIG".into(), path.display().to_string());
    env.insert("HOME".into(), sb.root.display().to_string());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.tool_output_cap, 200);
    assert_eq!(resolved.config.max_session_tokens, 5000);
    env.insert("ORDUST_TOOL_OUTPUT_CAP".into(), "100".into());
    env.insert("ORDUST_MAX_SESSION_TOKENS".into(), "0".into());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.tool_output_cap, 100);
    assert_eq!(resolved.config.max_session_tokens, 0);
    let (overrides, _) = parse_args([
        "--tool-output-cap", "77", "--max-session-tokens", "0",
    ].into_iter().map(str::to_string), false).unwrap();
    let resolved = resolve(overrides, &env).unwrap();
    assert_eq!(resolved.config.tool_output_cap, 77);
    assert_eq!(resolved.config.max_session_tokens, 0);
    fs::write(&path, r#"{"api_key":"k","model":"m","tool_output_cap":0}"#).unwrap();
    let mut no_env_cap = env.clone();
    no_env_cap.remove("ORDUST_TOOL_OUTPUT_CAP");
    assert!(resolve(CliOverrides::default(), &no_env_cap).is_err());

    let mut clean = env.clone();
    clean.remove("ORDUST_CONFIG");
    clean.remove("ORDUST_TOOL_OUTPUT_CAP");
    clean.remove("ORDUST_MAX_SESSION_TOKENS");
    clean.insert("OPENAI_API_KEY".into(), "k".into());
    clean.insert("ORDUST_MODEL".into(), "m".into());
    let defaults = resolve(CliOverrides::default(), &clean).unwrap();
    assert_eq!(DEFAULT_TOOL_OUTPUT_CAP, 50 * 1024);
    assert_eq!(defaults.config.tool_output_cap, 50 * 1024);
    assert_eq!(defaults.config.max_session_tokens, DEFAULT_MAX_SESSION_TOKENS);

    fs::write(&path, r#"{"api_key":"k","model":"m","tool_output_cap":51200}"#).unwrap();
    assert_eq!(resolve(CliOverrides::default(), &no_env_cap).unwrap().config.tool_output_cap, 51200);
    fs::write(&path, r#"{"api_key":"k","model":"m","tool_output_cap":51201}"#).unwrap();
    let err = resolve(CliOverrides::default(), &no_env_cap).unwrap_err();
    assert!(err.contains("tool_output_cap must be between 1 and 51200 bytes"), "{}", err);
    let mut env_high = no_env_cap.clone();
    env_high.insert("ORDUST_TOOL_OUTPUT_CAP".into(), "51201".into());
    let err = resolve(CliOverrides::default(), &env_high).unwrap_err();
    assert!(err.contains("tool_output_cap must be between 1 and 51200 bytes"), "{}", err);
    let (over_high, _) = parse_args(["--tool-output-cap", "51201"].into_iter().map(str::to_string), false).unwrap();
    let err = resolve(over_high, &no_env_cap).unwrap_err();
    assert!(err.contains("tool_output_cap must be between 1 and 51200 bytes"), "{}", err);
    let (over_max, _) = parse_args(["--tool-output-cap", "51200"].into_iter().map(str::to_string), false).unwrap();
    assert_eq!(resolve(over_max, &no_env_cap).unwrap().config.tool_output_cap, 51200);
}

#[test]
fn tool_output_cap_applies_to_bash_read_grep_and_glob_with_markers() {
    let sb = sandbox("tool-cap-apply");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let big = "L".repeat(1200);
    fs::write(cwd.join("big.txt"), format!("{}\n{}", big, big)).unwrap();
    for i in 0..8 {
        let long_path = format!("{}{}", "p".repeat(80), i);
        fs::write(cwd.join(long_path), "x").unwrap();
    }
    let calls = vec![
        tool_frame(0, Some("c1"), Some("bash"), Some(&json!({"command": "seq 1 400"}).to_string()), None),
        tool_frame(1, Some("c2"), Some("read"), Some(&json!({"path": "big.txt"}).to_string()), None),
        tool_frame(2, Some("c3"), Some("grep"), Some(&json!({"pattern": "L", "path": "big.txt"}).to_string()), None),
        tool_frame(3, Some("c4"), Some("glob"), Some(&json!({"pattern": "*"}).to_string()), Some("tool_calls")),
    ];
    let server = FakeServer::start(vec![
        Reply::sse(&calls),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let (ok, _, stderr) = run_with_env(&server.url, "root", &cwd, &sb.root, &sb.state, &["--tool-output-cap", "300"]);
    assert!(ok, "stderr: {}", stderr);
    let state = load_state(&sb.state).unwrap();
    let agent = &state.agents[0];
    let raw = fs::read_to_string(&agent.session_file).unwrap();
    let history = raw.lines().rev().find_map(|l| serde_json::from_str::<Vec<ordust::Message>>(l).ok()).unwrap();
    let results: Vec<&str> = history.iter().filter(|m| m.role == "tool")
        .map(|m| m.content.as_deref().unwrap_or("")).collect();
    assert_eq!(results.len(), 4, "results: {:?}", results);
    for result in &results {
        assert!(result.contains("... [truncated"), "not truncated: {}", &result[..result.len().min(120)]);
        assert!(result.len() <= 300, "byte cap exceeded: {}", result.len());
    }
    assert!(results[1].contains("bytes"), "read marker should report omitted bytes: {}", results[1]);
    assert!(results[0].contains("bytes"), "bash marker should report omitted bytes: {}", results[0]);
    drop(server);
}

#[test]
fn default_line_cap_bounds_many_short_lines_and_huge_file_read() {
    let sb = sandbox("line-cap");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let lines: String = (1..=600).map(|i| format!("row{}\n", i)).collect();
    fs::write(cwd.join("many.txt"), &lines).unwrap();
    let tall: String = (1..=2500).map(|i| format!("row{}-{}\n", i, "x".repeat(30))).collect();
    fs::write(cwd.join("tall.txt"), &tall).unwrap();
    let long = "L".repeat(60_000);
    fs::write(cwd.join("long.txt"), &long).unwrap();
    let utf8 = "é".repeat(30_000);
    fs::write(cwd.join("utf8.txt"), &utf8).unwrap();
    let calls = vec![
        tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "many.txt"}).to_string()), None),
        tool_frame(1, Some("c2"), Some("read"), Some(&json!({"path": "tall.txt"}).to_string()), None),
        tool_frame(2, Some("c3"), Some("read"), Some(&json!({"path": "long.txt"}).to_string()), None),
        tool_frame(3, Some("c4"), Some("read"), Some(&json!({"path": "utf8.txt"}).to_string()), Some("tool_calls")),
    ];
    let server = FakeServer::start(vec![
        Reply::sse(&calls),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let (ok, _, stderr) = run_with_env(&server.url, "root", &cwd, &sb.root, &sb.state, &[]);
    assert!(ok, "stderr: {}", stderr);
    let state = load_state(&sb.state).unwrap();
    let raw = fs::read_to_string(&state.agents[0].session_file).unwrap();
    let history = raw.lines().rev().find_map(|l| serde_json::from_str::<Vec<ordust::Message>>(l).ok()).unwrap();
    let results: Vec<&str> = history.iter().filter(|m| m.role == "tool")
        .map(|m| m.content.as_deref().unwrap_or("")).collect();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0], lines.trim_end(), "600 lines fit in 50KB/2000-line cap");
    for result in &results[1..] {
        assert!(result.contains("... [truncated"), "not truncated: {}", &result[..result.len().min(120)]);
        assert!(result.len() <= 50 * 1024, "byte cap exceeded: {}", result.len());
        assert!(result.lines().count() <= 2000, "line cap exceeded: {}", result.lines().count());
        assert!(!result.contains('\u{FFFD}'), "invalid UTF-8 boundary in truncated output");
    }
    assert!(results[1].contains("bytes") && results[1].contains("lines"), "tall marker: {}", &results[1][..results[1].len().min(200)]);
    assert!(results[2].contains("bytes"), "long marker: {}", &results[2][..results[2].len().min(200)]);
    drop(server);
}

#[test]
fn universal_hard_cap_covers_write_edit_spawn_and_errors() {
    let sb = sandbox("universal-cap");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let huge = format!("{}MARKER{}", "X".repeat(3900), "X".repeat(3900));
    let child_text = "C".repeat(4000);
    let calls = vec![
        tool_frame(0, Some("c1"), Some("write"), Some(&json!({"path": "a.txt", "content": huge}).to_string()), None),
        tool_frame(1, Some("c2"), Some("edit"), Some(&json!({"path": "a.txt", "old": "MARKER", "new": "Y".repeat(3900)}).to_string()), None),
        tool_frame(2, Some("c3"), Some("spawn_agent"), Some(&json!({"prompt": "hi"}).to_string()), None),
        tool_frame(3, Some("c4"), Some("spawn_agent"), Some(&json!({"prompt": "hi", "role": "z".repeat(4000)}).to_string()), None),
        tool_frame(4, Some("c5"), Some("unknown_tool"), Some(&json!({}).to_string()), Some("tool_calls")),
    ];
    let server = FakeServer::start(vec![
        Reply::sse(&calls),
        Reply::sse(&[text_frame(&child_text, Some("stop"))]),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let (ok, _, stderr) = run_with_env(&server.url, "root", &cwd, &sb.root, &sb.state, &["--tool-output-cap", "1000"]);
    assert!(ok, "stderr: {}", stderr);
    let state = load_state(&sb.state).unwrap();
    let raw = fs::read_to_string(&state.agents[0].session_file).unwrap();
    let history = raw.lines().rev().find_map(|l| serde_json::from_str::<Vec<ordust::Message>>(l).ok()).unwrap();
    let results: Vec<&str> = history.iter().filter(|m| m.role == "tool")
        .map(|m| m.content.as_deref().unwrap_or("")).collect();
    assert_eq!(results.len(), 5, "results: {:?}", results.iter().map(|r| &r[..r.len().min(60)]).collect::<Vec<_>>());
    for result in &results {
        assert!(result.len() <= 1000, "cap exceeded: {} bytes", result.len());
        assert!(result.lines().count() <= 2000, "line cap exceeded");
        assert!(!result.contains('\u{FFFD}'), "invalid UTF-8 boundary");
    }
    assert!(results[0].contains("... [truncated") && results[0].contains("bytes"), "write diff not capped: {}", &results[0][..results[0].len().min(120)]);
    assert!(results[1].contains("... [truncated") && results[1].contains("bytes"), "edit diff not capped: {}", &results[1][..results[1].len().min(120)]);
    assert!(results[2].contains("... [truncated") && results[2].contains("bytes"), "spawn_agent output not capped: {}", &results[2][..results[2].len().min(120)]);
    assert!(results[3].starts_with("error:") && results[3].contains("... [truncated"), "tool error not capped: {}", &results[3][..results[3].len().min(120)]);
    assert_eq!(results[4], "error: unknown tool unknown_tool", "short outputs unchanged: {}", results[4]);
    drop(server);
}

fn session_snapshot(path: &Path) -> Vec<Message> {
    let raw = fs::read_to_string(path).unwrap();
    raw.lines().rev().find_map(|l| serde_json::from_str::<Vec<Message>>(l).ok()).unwrap()
}

#[test]
fn max_session_tokens_rolls_over_before_next_request_and_zero_is_unlimited() {
    let usage = sse_frame(json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50}}));
    let s1 = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls")), usage.clone()]),
        Reply::sse(&[text_frame("two", Some("stop")), usage.clone()]),
    ]);
    let (ok, stdout, stderr) = run_extra(&s1.url, &["--max-session-tokens", "120"]);
    assert!(ok, "should roll over and continue; stderr: {}", stderr);
    assert_eq!(s1.stream_requests().len(), 2);
    assert!(stdout.contains("two"), "stdout: {}", stdout);
    assert!(stderr.contains("token budget exceeded (150/120 tokens); started new session ("), "stderr: {}", stderr);
    assert!(stderr.contains("-1.jsonl"), "stderr: {}", stderr);
    let s1_req = s1.stream_requests()[1]["messages"].as_array().unwrap().clone();
    assert!(s1_req.iter().any(|m| m["role"] == "assistant") && s1_req.iter().any(|m| m["role"] == "tool"), "context lost: {:?}", s1_req);
    assert_no_orphans(&s1_req);
    drop(s1);

    let s2 = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[text_frame("two", Some("stop")), usage.clone()]),
    ]);
    let (ok2, _, stderr2) = run_extra(&s2.url, &["--max-session-tokens", "0"]);
    assert!(ok2, "stderr: {}", stderr2);
    assert_eq!(s2.stream_requests().len(), 2);
    assert!(!stderr2.contains("started new session"), "stderr: {}", stderr2);
    drop(s2);
}

#[test]
fn session_rollover_preserves_history_and_resets_counters() {
    let sb = sandbox("session-rollover");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let usage = sse_frame(json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50, "cached_tokens": 20}}));
    let server = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls")), usage.clone()]),
        Reply::sse(&[text_frame("final reply", Some("stop")), usage.clone()]),
    ]);
    let mut state = state_with(&cwd, &sb.state);
    state.agents[0].prompt_tokens = 249_960;
    state.agents[0].completion_tokens = 40;
    state.agents[0].cached_tokens = 7;
    state.agents[0].reported_cost = 0.5;
    state.agents[0].last_tok_s = 12.0;
    state.agents[0].token_ratio = 1.25;
    let prior = vec![msg("user", Some("older question")), msg("assistant", Some("older answer"))];
    fs::write(sb.state.join("sessions/a1.jsonl"), format!("{}\n", serde_json::to_string(&prior).unwrap())).unwrap();
    let rt = runtime(&server.url, state, &sb.state, 1_000_000);
    let mut sink = VecSink::default();
    let agent = rt.state.lock().unwrap().agents[0].clone();
    let result = run_agent_turn(&rt, &agent, "brief", &mut sink);
    assert_eq!(result.unwrap(), "final reply");
    assert_eq!(server.stream_requests().len(), 2);
    let notices: Vec<&str> = sink.0.iter().filter_map(|e| match e {
        EngineEvent::Notice(t) => Some(t.as_str()), _ => None,
    }).collect();
    assert!(notices.iter().any(|t| t.contains("token budget exceeded (250000/250000 tokens); started new session (a1-1.jsonl)")), "{:?}", notices);
    let archive = sb.state.join("sessions/a1-1.jsonl");
    assert!(archive.exists());
    let archived = session_snapshot(&archive);
    assert!(archived.iter().any(|m| m.content.as_deref() == Some("older answer")));
    assert!(!archived.iter().any(|m| m.role == "tool"));
    let agent = rt.state.lock().unwrap().agents[0].clone();
    assert_eq!(agent.session_file, sb.state.join("sessions/a1.jsonl").display().to_string());
    assert_eq!(agent.prompt_tokens, 200);
    assert_eq!(agent.completion_tokens, 100);
    assert_eq!(agent.cached_tokens, 40);
    assert_eq!(agent.reported_cost, 0.0);
    assert!((0.5..=2.0).contains(&agent.token_ratio));
    let fresh = session_snapshot(Path::new(&agent.session_file));
    assert!(fresh.iter().any(|m| m.content.as_deref() == Some("older answer")));
    assert!(fresh.iter().any(|m| m.content.as_deref() == Some("brief")));
    assert!(fresh.iter().any(|m| m.content.as_deref() == Some("final reply")));
    assert_no_orphans(&fresh.iter().map(|m| serde_json::to_value(m).unwrap()).collect::<Vec<_>>());
    drop(server);
}

#[test]
fn session_rollover_repeats_for_multi_turn_tool_loops() {
    let sb = sandbox("session-rollover-multi");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let usage = sse_frame(json!({"choices": [], "usage": {"prompt_tokens": 249_950, "completion_tokens": 50}}));
    let call = tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call.clone(), usage.clone()]),
        Reply::sse(&[call, usage.clone()]),
        Reply::sse(&[text_frame("done", Some("stop")), usage.clone()]),
    ]);
    let state = state_with(&cwd, &sb.state);
    let rt = runtime(&server.url, state, &sb.state, 1_000_000);
    let mut sink = VecSink::default();
    let agent = rt.state.lock().unwrap().agents[0].clone();
    assert_eq!(run_agent_turn(&rt, &agent, "brief", &mut sink).unwrap(), "done");
    assert_eq!(server.stream_requests().len(), 3);
    let notices: Vec<&str> = sink.0.iter().filter_map(|e| match e {
        EngineEvent::Notice(t) => Some(t.as_str()), _ => None,
    }).collect();
    assert!(notices.iter().any(|t| t.contains("a1-1.jsonl")), "{:?}", notices);
    assert!(notices.iter().any(|t| t.contains("a1-2.jsonl")), "{:?}", notices);
    assert!(sb.state.join("sessions/a1-1.jsonl").exists());
    assert!(sb.state.join("sessions/a1-2.jsonl").exists());
    let agent = rt.state.lock().unwrap().agents[0].clone();
    assert_eq!(agent.session_file, sb.state.join("sessions/a1.jsonl").display().to_string());
    assert_eq!(agent.prompt_tokens, 249_950);
    assert_eq!(agent.completion_tokens, 50);
    let fresh = session_snapshot(Path::new(&agent.session_file));
    assert_no_orphans(&fresh.iter().map(|m| serde_json::to_value(m).unwrap()).collect::<Vec<_>>());
    assert!(fresh.iter().filter(|m| m.role == "tool").count() >= 2);
    drop(server);
}

#[test]
fn session_archive_handles_relative_and_missing_files() {
    let sb = sandbox("session-archive-paths");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let mut state = state_with(&cwd, &sb.state);
    state.agents[0].session_file = "a1.jsonl".into();
    let (engine, _rx) = ordust::Engine::new(common::config("http://127.0.0.1:1", 1000), state, sb.state.clone());
    assert_eq!(engine.new_session("a1").unwrap(), "");
    assert_eq!(engine.rt.state.lock().unwrap().agents[0].session_file, sb.state.join("sessions/a1.jsonl").display().to_string());
    fs::write(sb.state.join("sessions/a1.jsonl"), "[]\n").unwrap();
    assert_eq!(engine.new_session("a1").unwrap(), "a1-1.jsonl");
    assert!(sb.state.join("sessions/a1-1.jsonl").exists());
    assert_eq!(engine.new_session("a1").unwrap(), "");
}

#[test]
fn help_lists_tool_and_budget_flags() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for token in [
        "tool_output_cap", "ORDUST_TOOL_OUTPUT_CAP", "--tool-output-cap",
        "max_session_tokens", "ORDUST_MAX_SESSION_TOKENS", "--max-session-tokens",
    ] {
        assert!(text.contains(token), "missing {} in help: {}", token, text);
    }
}
