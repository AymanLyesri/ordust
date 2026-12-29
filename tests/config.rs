use ordust::config::{parse_args, resolve, CliOverrides, USAGE};
use ordust::{reconcile_stale_status, DEFAULT_BASE_URL, DEFAULT_CONTEXT_CAP, DEFAULT_MAX_TURNS};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Sandbox(root)
}

fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ordust"));
    for k in ["OPENAI_API_KEY", "OPENAI_BASE_URL", "ORDUST_MODEL", "ORDUST_STATE_DIR", "ORDUST_CONFIG", "ORDUST_TOOL_OUTPUT_CAP", "ORDUST_MAX_SESSION_TOKENS"] {
        cmd.env_remove(k);
    }
    cmd
}

#[test]
fn config_resolution_precedence_flags_env_file_defaults() {
    let sb = sandbox("config-precedence");
    let cfg = sb.0.join("config.json");
    let prompt = sb.0.join("prompt.txt");
    let file_state = sb.0.join("file-state");
    let env_state = sb.0.join("env-state");
    let flag_state = sb.0.join("flag-state");
    fs::write(&prompt, "FROM FILE PROMPT").unwrap();
    fs::write(&cfg, serde_json::json!({
        "base_url": "http://file-base",
        "api_key": "file-key",
        "model": "file-model",
        "system_prompt_file": prompt.display().to_string(),
        "context_cap": 111,
        "max_turns": 4,
        "state_dir": file_state.display().to_string()
    }).to_string()).unwrap();

    let base_env = env_map(&[("ORDUST_CONFIG", cfg.display().to_string().as_str()), ("HOME", sb.0.display().to_string().as_str())]);
    let r = resolve(CliOverrides::default(), &base_env).unwrap();
    assert_eq!(r.config.base_url, "http://file-base");
    assert_eq!(r.config.api_key, "file-key");
    assert_eq!(r.config.model, "file-model");
    assert_eq!(r.config.system_prompt, "FROM FILE PROMPT");
    assert_eq!(r.config.context_cap, 111);
    assert!(r.config.context_cap_explicit);
    assert_eq!(r.config.max_turns, 4);
    assert_eq!(r.state_dir, file_state);

    let env = env_map(&[
        ("ORDUST_CONFIG", cfg.display().to_string().as_str()),
        ("HOME", sb.0.display().to_string().as_str()),
        ("OPENAI_BASE_URL", "http://env-base"),
        ("OPENAI_API_KEY", "env-key"),
        ("ORDUST_MODEL", "env-model"),
        ("ORDUST_STATE_DIR", env_state.display().to_string().as_str()),
    ]);
    let r = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(r.config.base_url, "http://env-base");
    assert_eq!(r.config.api_key, "env-key");
    assert_eq!(r.config.model, "env-model");
    assert_eq!(r.state_dir, env_state);
    assert_eq!(r.config.system_prompt, "FROM FILE PROMPT");
    assert_eq!(r.config.context_cap, 111);
    assert_eq!(r.config.max_turns, 4);

    let flag_prompt = sb.0.join("flag-prompt.txt");
    fs::write(&flag_prompt, "FROM FLAG PROMPT").unwrap();
    let (overrides, name) = parse_args([
        "--model", "flag-model",
        "--system-prompt-file", flag_prompt.display().to_string().as_str(),
        "--context-cap", "222",
        "--max-turns", "9",
        "--state-dir", flag_state.display().to_string().as_str(),
    ].map(str::to_string), true).unwrap();
    assert_eq!(name, None);
    let r = resolve(overrides, &env).unwrap();
    assert_eq!(r.config.model, "flag-model");
    assert_eq!(r.config.system_prompt, "FROM FLAG PROMPT");
    assert_eq!(r.config.context_cap, 222);
    assert!(r.config.context_cap_explicit);
    assert_eq!(r.config.max_turns, 9);
    assert_eq!(r.state_dir, flag_state);
    assert_eq!(r.config.api_key, "env-key");
    assert_eq!(r.config.base_url, "http://env-base");

    let defaults_env = env_map(&[("HOME", sb.0.display().to_string().as_str())]);
    let err = resolve(CliOverrides::default(), &defaults_env).unwrap_err();
    assert!(err.contains("OPENAI_API_KEY") && err.contains("config.json"), "{}", err);
    let (overrides, _) = parse_args(["--model", "m", "--context-cap=333", "--max-turns=7"].into_iter().map(str::to_string), false).unwrap();
    let missing_key = resolve(overrides.clone(), &defaults_env).unwrap_err();
    assert!(missing_key.contains("OPENAI_API_KEY") && missing_key.contains("config.json"), "{}", missing_key);
    let mut with_key = defaults_env.clone();
    with_key.insert("OPENAI_API_KEY".into(), "k".into());
    let r = resolve(overrides, &with_key).unwrap();
    assert_eq!(r.config.base_url, DEFAULT_BASE_URL);
    assert_eq!(r.config.context_cap, 333);
    assert_eq!(r.config.max_turns, 7);
    assert_eq!(r.config.system_prompt, "");
    assert_eq!(r.state_dir, sb.0.join(".local/state/ordust"));
    assert_eq!(DEFAULT_CONTEXT_CAP, 1_000_000);
    assert_eq!(r.config.context_cap, 333);
    let mut default_env = with_key.clone();
    default_env.insert("ORDUST_MODEL".into(), "m".into());
    let default_cap = resolve(CliOverrides::default(), &default_env).unwrap();
    assert!(!default_cap.config.context_cap_explicit);
    assert_eq!(default_cap.config.context_cap, 1_000_000);
    assert_eq!(DEFAULT_MAX_TURNS, 1000);
    assert!(USAGE.contains("ORDUST_CONFIG") && USAGE.contains("OPENAI_API_KEY"));
}

#[test]
fn missing_key_model_and_bad_config_report_clear_errors() {
    let sb = sandbox("config-errors");
    let cfg = sb.0.join("config.json");
    let env = env_map(&[("ORDUST_CONFIG", cfg.display().to_string().as_str())]);
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("OPENAI_API_KEY") && err.contains(&cfg.display().to_string()), "{}", err);
    let mut with_key = env.clone();
    with_key.insert("OPENAI_API_KEY".into(), "k".into());
    let err = resolve(CliOverrides::default(), &with_key).unwrap_err();
    assert!(err.contains("ORDUST_MODEL") && err.contains(&cfg.display().to_string()), "{}", err);

    fs::write(&cfg, "{not json").unwrap();
    let err = resolve(CliOverrides::default(), &with_key).unwrap_err();
    assert!(err.contains(&cfg.display().to_string()) && err.contains("config"), "{}", err);

    fs::write(&cfg, serde_json::json!({"context_cap": 0, "api_key": "k", "model": "m"}).to_string()).unwrap();
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("context_cap") && err.contains(&cfg.display().to_string()), "{}", err);

    fs::write(&cfg, "{}").unwrap();
    let out = bin().env("ORDUST_CONFIG", &cfg).arg("gui").output().unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("OPENAI_API_KEY") && stderr.contains(&cfg.display().to_string()), "{}", stderr);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\x1b[?1049h"), "alt screen entered on error");

    fs::write(&cfg, "{bad").unwrap();
    let out = bin().env("ORDUST_CONFIG", &cfg).env("OPENAI_API_KEY", "k").arg("gui").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(&cfg.display().to_string()));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\x1b[?1049h"), "alt screen entered on bad config");
}

#[test]
fn gui_flags_parse_and_reach_config() {
    let sb = sandbox("gui-flags");
    let prompt = sb.0.join("sys.txt");
    fs::write(&prompt, "SYSTEM PROMPT").unwrap();
    let state_flag = sb.0.join("st").display().to_string();
    let prompt_flag = prompt.display().to_string();
    let args = [
        "--state-dir", state_flag.as_str(),
        "--model", "my-model",
        "--system-prompt-file", prompt_flag.as_str(),
        "--context-cap", "1234",
        "--max-turns", "8",
    ];
    let (overrides, name) = parse_args(args.into_iter().map(str::to_string), false).unwrap();
    assert_eq!(name, None);
    let env = env_map(&[("OPENAI_API_KEY", "k")]);
    let r = resolve(overrides, &env).unwrap();
    assert_eq!(r.config.model, "my-model");
    assert_eq!(r.config.system_prompt, "SYSTEM PROMPT");
    assert_eq!(r.config.context_cap, 1234);
    assert!(r.config.context_cap_explicit);
    assert_eq!(r.config.max_turns, 8);
    assert_eq!(r.state_dir, sb.0.join("st"));

    let bad = bin().args(["gui", "--context-cap", "0"]).env("OPENAI_API_KEY", "k").output().unwrap();
    assert!(!bad.status.success());
    assert!(!String::from_utf8_lossy(&bad.stdout).contains("\x1b[?1049h"));
}

#[test]
fn bare_ordust_boots_gui_config_resolution() {
    let sb = sandbox("bare");
    let cfg = sb.0.join("config.json");
    fs::write(&cfg, "{}").unwrap();
    let bare = bin().env("ORDUST_CONFIG", &cfg).output().unwrap();
    let gui = bin().env("ORDUST_CONFIG", &cfg).arg("gui").output().unwrap();
    assert!(!bare.status.success());
    assert_eq!(bare.status.code(), gui.status.code());
    assert_eq!(bare.stderr, gui.stderr);
    let stderr = String::from_utf8_lossy(&bare.stderr);
    assert!(stderr.contains("OPENAI_API_KEY") && stderr.contains(&cfg.display().to_string()), "{}", stderr);
    assert!(!String::from_utf8_lossy(&bare.stdout).contains("\x1b[?1049h"));

    let state = sb.0.join("state").display().to_string();
    let bad = bin().args(["--state-dir", state.as_str(), "--model", "m", "--context-cap", "0"])
        .env("OPENAI_API_KEY", "k").output().unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--context-cap"), "{}", String::from_utf8_lossy(&bad.stderr));
    assert!(!String::from_utf8_lossy(&bad.stdout).contains("\x1b[?1049h"));

    for flag in ["--help", "-h"] {
        let help = bin().arg(flag).output().unwrap();
        assert!(help.status.success());
        let out = String::from_utf8_lossy(&help.stdout);
        assert!(out.contains("usage: ordust [") && out.contains("default: GUI"), "{}", out);
        assert!(!out.contains("\x1b[?1049h"));
    }
}

#[test]
fn stale_working_status_reconciled_and_tree_readonly() {
    let sb = sandbox("stale");
    let path = sb.0.join("state.json");
    let state = serde_json::json!({
        "agents": [{
            "id": "a1", "name": "root", "parent_id": null,
            "workspace": "w1", "cwd": sb.0.display().to_string(),
            "status": "working", "session_file": "", "created": 1
        }],
        "workspaces": [{"id": "w1", "name": "proj", "path": sb.0.display().to_string()}]
    });
    let raw = serde_json::to_string_pretty(&state).unwrap();
    fs::write(&path, &raw).unwrap();

    let out = bin().args(["tree", "--state-dir", sb.0.display().to_string().as_str()]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("[working]"));
    assert_eq!(fs::read_to_string(&path).unwrap(), raw, "tree rewrote state.json");

    let reconciled = reconcile_stale_status(&sb.0).unwrap();
    assert_eq!(reconciled.agents[0].status, "idle");
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["agents"][0]["status"], "idle");
}

#[test]
fn retry_and_timeout_config_keys_precedence_and_validation() {
    let sb = sandbox("retry-config");
    let cfg = sb.0.join("config.json");
    fs::write(&cfg, serde_json::json!({
        "api_key": "k", "model": "m",
        "max_retries": 5, "retry_base_ms": 300, "request_timeout_s": 45
    }).to_string()).unwrap();
    let env = env_map(&[
        ("ORDUST_CONFIG", cfg.display().to_string().as_str()),
        ("HOME", sb.0.display().to_string().as_str()),
    ]);
    let r = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(r.config.max_retries, 5);
    assert_eq!(r.config.retry_base_ms, 300);
    assert_eq!(r.config.request_timeout_s, 45);
    assert!(USAGE.contains("max_retries") && USAGE.contains("retry_base_ms") && USAGE.contains("request_timeout_s"));

    let mut env2 = env.clone();
    env2.insert("ORDUST_MAX_RETRIES".into(), "7".into());
    env2.insert("ORDUST_RETRY_BASE_MS".into(), "75".into());
    env2.insert("ORDUST_REQUEST_TIMEOUT_S".into(), "90".into());
    let r = resolve(CliOverrides::default(), &env2).unwrap();
    assert_eq!(r.config.max_retries, 7);
    assert_eq!(r.config.retry_base_ms, 75);
    assert_eq!(r.config.request_timeout_s, 90);

    let (overrides, _) = parse_args([
        "--max-retries", "2", "--retry-base-ms", "40", "--request-timeout-s", "15"
    ].into_iter().map(str::to_string), false).unwrap();
    let r = resolve(overrides, &env2).unwrap();
    assert_eq!(r.config.max_retries, 2);
    assert_eq!(r.config.retry_base_ms, 40);
    assert_eq!(r.config.request_timeout_s, 15);

    let defaults = env_map(&[
        ("HOME", sb.0.display().to_string().as_str()),
        ("OPENAI_API_KEY", "k"),
        ("ORDUST_MODEL", "m"),
    ]);
    let r = resolve(CliOverrides::default(), &defaults).unwrap();
    assert_eq!(r.config.max_retries, 3);
    assert_eq!(r.config.retry_base_ms, 250);
    assert_eq!(r.config.request_timeout_s, 120);

    for key in ["max_retries", "retry_base_ms", "request_timeout_s"] {
        fs::write(&cfg, serde_json::json!({"api_key": "k", "model": "m", key: 0}).to_string()).unwrap();
        let err = resolve(CliOverrides::default(), &env).unwrap_err();
        assert!(err.contains(key) && err.contains(&cfg.display().to_string()), "{}: {}", key, err);
    }
    let mut bad_cli = env.clone();
    bad_cli.insert("ORDUST_RETRY_BASE_MS".into(), "0".into());
    let err = resolve(CliOverrides::default(), &bad_cli).unwrap_err();
    assert!(err.contains("ORDUST_RETRY_BASE_MS") && err.contains("positive integer"), "{}", err);
    assert!(!bin().args(["gui", "--max-retries", "0"]).env("OPENAI_API_KEY", "k").output().unwrap().status.success());
}

#[test]
fn config_headers_parsed_and_validated() {
    let sb = sandbox("config-headers");
    let cfg = sb.0.join("config.json");
    let env = env_map(&[("ORDUST_CONFIG", cfg.display().to_string().as_str())]);
    fs::write(&cfg, serde_json::json!({
        "api_key": "k",
        "model": "m",
        "headers": {"x-org-id": "org-1", "x-opencode-session": "sess-1"}
    }).to_string()).unwrap();
    let r = resolve(CliOverrides::default(), &env).unwrap();
    assert_eq!(r.config.headers.get("x-org-id").map(String::as_str), Some("org-1"));
    assert_eq!(r.config.headers.get("x-opencode-session").map(String::as_str), Some("sess-1"));
    assert!(USAGE.contains("headers"));

    fs::write(&cfg, serde_json::json!({
        "api_key": "k", "model": "m", "headers": ["x-org-id"]
    }).to_string()).unwrap();
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("headers") && err.contains(&cfg.display().to_string()), "{}", err);

    fs::write(&cfg, serde_json::json!({
        "api_key": "k", "model": "m", "headers": {"x-org-id": 42}
    }).to_string()).unwrap();
    let err = resolve(CliOverrides::default(), &env).unwrap_err();
    assert!(err.contains("headers") && err.contains(&cfg.display().to_string()), "{}", err);
    let out = bin().env("ORDUST_CONFIG", &cfg).arg("gui").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("headers"));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\x1b[?1049h"));
}
