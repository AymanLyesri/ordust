mod common;

use common::{sandbox, sse_frame, text_frame, tool_frame, FakeServer, Reply};
use ordust::config::{parse_args, resolve, CliOverrides};
use ordust::{load_state, DEFAULT_MAX_SESSION_TOKENS, DEFAULT_TOOL_OUTPUT_CAP};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

fn run_extra(url: &str, extra: &[&str]) -> (bool, String, String) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sb = sandbox(&format!("skills-extra-{}", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let skills = sb.root.join("no-skills");
    run_with_env(url, "root", &sb.root, &sb.root, &sb.state, &skills, extra)
}

fn run_with_env(url: &str, name: &str, cwd: &Path, home: &Path, state: &Path, skills: &Path, extra: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run")
        .arg("--name").arg(name)
        .args(extra)
        .current_dir(cwd)
        .env("HOME", home)
        .env("ORDUST_SKILLS_DIR", skills)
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

#[test]
fn skills_catalog_parsed_and_ordo_skill_and_role_profile_preloaded() {
    let sb = sandbox("skills-catalog");
    let skills = sb.root.join("skills");
    let cwd = sb.root.join("proj");
    let home = sb.root.join("home");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(skills.join("alpha")).unwrap();
    fs::create_dir_all(skills.join("beta")).unwrap();
    fs::create_dir_all(skills.join("ordo-orchestration/agents")).unwrap();
    fs::write(skills.join("alpha/SKILL.md"), "---\nname: alpha-tool\ndescription: First skill description\n---\nbody").unwrap();
    fs::write(skills.join("beta/SKILL.md"), "# Beta heading\n\nSome details").unwrap();
    fs::write(skills.join("ordo-orchestration/SKILL.md"), "---\nname: ordo-orchestration\ndescription: Ordo skill\n---\nORDO_MARKER use orq dispatch").unwrap();
    fs::write(skills.join("ordo-orchestration/agents/worker.md"), "ORDO_WORKER_PROFILE").unwrap();
    fs::write(cwd.join("AGENTS.md"), "PROJECT_AGENTS_MARKER").unwrap();

    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (ok, _, stderr) = run_with_env(&server.url, "worker-task", &cwd, &home, &sb.state, &skills, &[]);
    assert!(ok, "stderr: {}", stderr);
    let reqs = server.stream_requests();
    let sys = reqs[0]["messages"][0]["content"].as_str().unwrap().to_string();
    let pos = |s: &str| sys.find(s).unwrap_or_else(|| panic!("missing {} in:\n{}", s, &sys[..sys.len().min(600)]));
    assert!(sys.contains("## Available skills"));
    assert!(sys.contains("- alpha-tool — First skill description"), "{}", sys);
    assert!(sys.contains("- beta — Beta heading"), "{}", sys);
    assert!(sys.contains("Do NOT search the filesystem"), "{}", sys);
    assert!(sys.contains("## Loaded skill: ordo-orchestration"), "{}", sys);
    assert!(sys.contains("ORDO_MARKER use orq dispatch"), "{}", sys);
    assert!(!sys.contains("description: Ordo skill"), "frontmatter should be stripped from loaded body");
    assert!(sys.contains("ORDO_WORKER_PROFILE"), "{}", sys);
    assert!(pos("## Role profile: worker") < pos("## Available skills"));
    assert!(pos("## Available skills") < pos("## Loaded skill: ordo-orchestration"));
    assert!(pos("## Loaded skill: ordo-orchestration") < pos("## Project AGENTS.md"));
    assert!(pos("alpha-tool") < pos("beta"));
    drop(server);
}

#[test]
fn missing_skills_dir_tolerated_and_ordo_body_capped() {
    let sb = sandbox("skills-caps");
    let skills = sb.root.join("missing");
    let cwd = sb.root.join("proj");
    let home = sb.root.join("home");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&home).unwrap();
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (ok, _, stderr) = run_with_env(&server.url, "root", &cwd, &home, &sb.state, &skills, &[]);
    assert!(ok, "stderr: {}", stderr);
    let sys = server.stream_requests()[0]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys.contains("## Available skills"));
    assert!(sys.contains("Do NOT search the filesystem"));
    assert!(!sys.contains("## Loaded skill:"));
    drop(server);

    fs::create_dir_all(skills.join("ordo-orchestration")).unwrap();
    let body = format!("ORDO_HEAD{}ORDO_TAIL", "x".repeat(12_000));
    fs::write(skills.join("ordo-orchestration/SKILL.md"), format!("---\nname: ordo-orchestration\n---\n{}", body)).unwrap();
    let server2 = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (ok2, _, stderr2) = run_with_env(&server2.url, "root", &cwd, &home, &sb.state, &skills, &[]);
    assert!(ok2, "stderr: {}", stderr2);
    let sys2 = server2.stream_requests()[0]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys2.contains("ORDO_HEAD") && !sys2.contains("ORDO_TAIL"));
    let section = sys2.split("## Loaded skill: ordo-orchestration").nth(1).unwrap();
    assert!(section.trim().len() <= 8 * 1024, "ordo body cap exceeded: {}", section.len());
    drop(server2);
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
    assert_eq!(resolved.config.skills_dir, sb.root.join(".agents/skills"));
    env.insert("ORDUST_TOOL_OUTPUT_CAP".into(), "100".into());
    env.insert("ORDUST_MAX_SESSION_TOKENS".into(), "0".into());
    env.insert("ORDUST_SKILLS_DIR".into(), "/tmp/ordust-scratch/skills".into());
    let resolved = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(resolved.config.tool_output_cap, 100);
    assert_eq!(resolved.config.max_session_tokens, 0);
    assert_eq!(resolved.config.skills_dir, Path::new("/tmp/ordust-scratch/skills"));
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
    clean.remove("ORDUST_SKILLS_DIR");
    clean.insert("OPENAI_API_KEY".into(), "k".into());
    clean.insert("ORDUST_MODEL".into(), "m".into());
    let defaults = resolve(CliOverrides::default(), &clean).unwrap();
    assert_eq!(defaults.config.tool_output_cap, DEFAULT_TOOL_OUTPUT_CAP);
    assert_eq!(defaults.config.max_session_tokens, DEFAULT_MAX_SESSION_TOKENS);
}

#[test]
fn tool_output_cap_applies_to_bash_read_grep_and_glob() {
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
    let (ok, _, stderr) = run_with_env(&server.url, "root", &cwd, &sb.root, &sb.state, &sb.root.join("no-skills"), &["--tool-output-cap", "300"]);
    assert!(ok, "stderr: {}", stderr);
    let state = load_state(&sb.state).unwrap();
    let agent = &state.agents[0];
    let raw = fs::read_to_string(&agent.session_file).unwrap();
    let history = raw.lines().rev().find_map(|l| serde_json::from_str::<Vec<ordust::Message>>(l).ok()).unwrap();
    let results: Vec<&str> = history.iter().filter(|m| m.role == "tool")
        .map(|m| m.content.as_deref().unwrap_or("")).collect();
    assert_eq!(results.len(), 4, "results: {:?}", results);
    for result in results {
        assert!(result.contains("... [truncated] ..."), "not truncated: {}", &result[..result.len().min(120)]);
        assert!(result.chars().count() <= 360, "cap exceeded: {}", result.chars().count());
    }
    drop(server);
}

#[test]
fn max_session_tokens_stops_before_next_request_and_zero_is_unlimited() {
    let usage = sse_frame(json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50}}));
    let s1 = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls")), usage.clone()]),
        Reply::sse(&[text_frame("two", Some("stop")), usage.clone()]),
    ]);
    let (ok, _, stderr) = run_extra(&s1.url, &["--max-session-tokens", "120"]);
    assert!(!ok, "should stop at budget; stderr: {}; reqs: {}", stderr, s1.stream_requests().len());
    assert_eq!(s1.stream_requests().len(), 1, "second request must not be sent");
    assert!(stderr.contains("token budget exceeded (150/120 tokens); start a new session or raise max_session_tokens"), "stderr: {}", stderr);
    drop(s1);

    let s2 = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": "Cargo.toml"}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[text_frame("two", Some("stop")), usage.clone()]),
    ]);
    let (ok2, _, stderr2) = run_extra(&s2.url, &["--max-session-tokens", "0"]);
    assert!(ok2, "stderr: {}", stderr2);
    assert_eq!(s2.stream_requests().len(), 2);
    drop(s2);
}

#[test]
fn help_lists_skills_and_budget_keys() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ordust")).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for token in [
        "skills_dir", "ORDUST_SKILLS_DIR", "tool_output_cap", "ORDUST_TOOL_OUTPUT_CAP",
        "--tool-output-cap", "max_session_tokens", "ORDUST_MAX_SESSION_TOKENS", "--max-session-tokens",
    ] {
        assert!(text.contains(token), "missing {} in help: {}", token, text);
    }
}
