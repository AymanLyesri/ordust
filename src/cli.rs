pub mod read;
pub mod write;

use serde_json::Value;
use std::path::{Path, PathBuf};

pub const CLI_COMMANDS: &[&str] = &[
    "sessions", "messages", "workspaces", "agents", "info", "profiles",
    "send", "profile", "model", "workspace", "session",
];

pub fn strip_state_dir(args: &[String]) -> (Option<PathBuf>, Vec<String>) {
    let mut state_dir = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--state-dir" {
            state_dir = iter.next().map(PathBuf::from);
        } else if let Some(value) = arg.strip_prefix("--state-dir=") {
            state_dir = Some(PathBuf::from(value));
        } else {
            rest.push(arg.clone());
        }
    }
    (state_dir, rest)
}

pub fn is_command(args: &[String]) -> bool {
    strip_state_dir(args).1.first()
        .and_then(|s| CLI_COMMANDS.iter().find(|c| **c == s.as_str()))
        .is_some()
}

pub fn resolve_state_dir(explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(crate::default_state_dir)
}

pub fn run(args: Vec<String>) -> Result<(), String> {
    let (explicit, rest) = strip_state_dir(&args);
    let state_dir = resolve_state_dir(explicit);
    let cmd = rest.first().map(String::as_str).unwrap_or("");
    let tail = &rest[1..];
    if CLI_COMMANDS[..6].contains(&cmd) {
        let json = tail.iter().any(|a| a == "--json");
        let (value, human) = read::run(cmd, tail, &state_dir)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&value).map_err(|e| format!("serialize json: {}", e))?);
        } else {
            println!("{}", human);
        }
        return Ok(());
    }
    let value = write::run(cmd, tail, &state_dir)?;
    println!("{}", format_result(&value));
    Ok(())
}

pub fn format_result(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        _ => value.as_object().map(|obj| {
            obj.iter().map(|(k, v)| {
                let text = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                format!("{}: {}", k, text)
            }).collect::<Vec<_>>().join(", ")
        }).unwrap_or_else(|| value.to_string()),
    }
}

pub fn config_path() -> PathBuf {
    std::env::var("ORDUST_CONFIG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join(".config/ordust/config.json")
        })
}

pub fn config_value(path: &Path) -> Option<Value> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(path).ok()?).ok()
}
