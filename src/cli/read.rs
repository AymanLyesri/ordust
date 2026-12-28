use crate::cli::{config_path, config_value};
use crate::control;
use crate::profiles;
use crate::types::{Agent, Message, State};
use crate::{default_state_dir, load_state, DEFAULT_CONTEXT_CAP};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn read_snapshot(path: &Path) -> Option<Vec<Message>> {
    let raw = fs::read_to_string(path).ok()?;
    let mut invalid = 0usize;
    let mut last: Option<Vec<Message>> = None;
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Vec<Message>>(line) {
            Ok(messages) => last = Some(messages),
            Err(_) => invalid += 1,
        }
    }
    if invalid > 0 {
        eprintln!("warning: {} had {} corrupt line(s); using last valid snapshot", path.display(), invalid);
    }
    last
}

fn session_file(state_dir: &Path, agent: &Agent) -> Result<PathBuf, String> {
    let p = PathBuf::from(&agent.session_file);
    if !agent.session_file.is_empty() && (p.is_absolute() || p.starts_with(state_dir)) {
        return Ok(p);
    }
    Ok(state_dir.join("sessions").join(format!("{}.jsonl", agent.id)))
}

fn owner_of<'a>(stem: &str, state: &'a State) -> Option<&'a Agent> {
    state.agents.iter()
        .filter(|a| a.session_file.ends_with(&format!("/{}.jsonl", stem)))
        .max_by_key(|a| a.session_file.len())
        .or_else(|| {
            state.agents.iter()
                .filter(|a| stem == a.id || stem.starts_with(&format!("{}-", a.id)))
                .max_by_key(|a| a.id.len())
        })
}

fn sessions(state_dir: &Path, state: &State, filter: Option<&str>) -> Value {
    let dir = state_dir.join("sessions");
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir).ok()
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("jsonl"))
            .collect())
        .unwrap_or_default();
    paths.sort();
    let entries: Vec<Value> = paths.into_iter().filter_map(|path| {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let stem = name.trim_end_matches(".jsonl");
        let owner = owner_of(stem, state);
        if let Some(f) = filter {
            if owner.map(|a| a.id.as_str() != f && a.name.as_str() != f).unwrap_or(true) {
                return None;
            }
        }
        let messages = read_snapshot(&path).unwrap_or_default();
        let preview = messages.iter().find(|m| m.role == "user")
            .and_then(|m| m.content.as_deref())
            .unwrap_or("")
            .lines().next().unwrap_or("")
            .replace(['\r', '\n'], " ");
        let active = owner.is_some_and(|a| session_file(state_dir, a).map(|p| p == path).unwrap_or(false));
        Some(json!({
            "file": name,
            "agent": owner.map(|a| a.id.clone()),
            "active": active,
            "messages": messages.len(),
            "preview": preview.chars().take(80).collect::<String>(),
        }))
    }).collect();
    Value::Array(entries)
}

fn messages(state_dir: &Path, state: &State, agent: &str, limit: Option<usize>) -> Result<Value, String> {
    let found = state.agents.iter().find(|a| a.id == agent || a.name == agent)
        .ok_or_else(|| format!("unknown agent {}", agent))?;
    let path = session_file(state_dir, found)?;
    let mut history = read_snapshot(&path).unwrap_or_default();
    if let Some(n) = limit {
        if n < history.len() {
            history = history.split_off(history.len() - n);
        }
    }
    let values: Vec<Value> = history.iter().map(|m| serde_json::to_value(m).unwrap_or(Value::Null)).collect();
    Ok(Value::Array(values))
}

fn workspaces(state: &State) -> Value {
    let entries: Vec<Value> = state.workspaces.iter().map(|w| {
        let agents: Vec<&Agent> = state.agents.iter().filter(|a| a.workspace == w.id).collect();
        json!({
            "id": w.id,
            "name": w.name,
            "path": w.path,
            "agents": agents.iter().map(|a| serde_json::to_value(a).unwrap_or(Value::Null)).collect::<Vec<_>>(),
        })
    }).collect();
    Value::Array(entries)
}

fn profiles(cwd: &Path) -> Value {
    let entries: Vec<Value> = profiles::KNOWN_PROFILES.iter().map(|name| {
        let info = profiles::profile_info(name, cwd);
        let skills: Vec<Value> = info.skills.iter().map(|s| json!({
            "name": s,
            "source": profiles::resolve_skill_source(s),
        })).collect();
        json!({
            "name": name,
            "description": info.description,
            "subagents": info.subagents,
            "source": profiles::resolve_profile_source(name, cwd),
            "skills": skills,
        })
    }).collect();
    Value::Array(entries)
}

fn info(state_dir: &Path, cwd: &Path) -> Value {
    let path = config_path();
    let cfg = config_value(&path);
    let base_url = cfg.as_ref().and_then(|v| v.get("base_url")).and_then(Value::as_str)
        .unwrap_or(crate::DEFAULT_BASE_URL);
    let model = cfg.as_ref().and_then(|v| v.get("model")).and_then(Value::as_str);
    let provider = cfg.as_ref().and_then(|v| v.get("provider")).and_then(Value::as_str);
    let context_cap = cfg.as_ref().and_then(|v| v.get("context_cap")).and_then(Value::as_u64)
        .unwrap_or(DEFAULT_CONTEXT_CAP as u64) as usize;
    let live = control::instance_info(state_dir).map(|i| json!({
        "pid": i.pid,
        "socket": i.socket,
        "exe": i.exe,
        "started": i.started,
    }));
    json!({
        "source_dir": env!("CARGO_MANIFEST_DIR"),
        "exe": std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        "version": env!("CARGO_PKG_VERSION"),
        "config_path": path.display().to_string(),
        "config_readable": cfg.is_some(),
        "state_dir": state_dir.display().to_string(),
        "default_state_dir": default_state_dir().display().to_string(),
        "model": model,
        "provider": crate::derive_provider(base_url, provider),
        "context_cap": context_cap,
        "core_sources": {
            "SKILL.md": profiles::ordo_core_source("SKILL.md"),
            "AGENTS.md": profiles::ordo_core_source("AGENTS.md"),
        },
        "profile_source": profiles::resolve_profile_source(profiles::DEFAULT_PROFILE, cwd),
        "skill_source": profiles::resolve_skill_source("ponytail"),
        "instance": live,
        "examples": [
            "ordust sessions --json",
            "ordust messages <agent> --limit 20 --json",
            "ordust workspaces --json",
            "ordust agents --json",
            "ordust info --json",
            "ordust profiles --json",
            "ordust send <agent> <prompt>",
            "ordust profile <agent> worker",
            "ordust model <agent> default",
            "ordust workspace add <path>",
            "ordust session new <agent>"
        ],
    })
}

fn human_lines(value: &Value) -> String {
    match value {
        Value::Array(items) => items.iter().map(|item| match item {
            Value::Object(map) => map.iter().map(|(k, v)| {
                let text = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                format!("{}={}", k, text)
            }).collect::<Vec<_>>().join(" | "),
            other => other.to_string(),
        }).collect::<Vec<_>>().join("\n"),
        Value::Object(map) => map.iter().map(|(k, v)| {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            format!("{}: {}", k, text)
        }).collect::<Vec<_>>().join("\n"),
        other => other.to_string(),
    }
}

pub fn run(cmd: &str, args: &[String], state_dir: &Path) -> Result<(Value, String), String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    match cmd {
        "info" => {
            let value = info(state_dir, &cwd);
            let human = human_lines(&value);
            Ok((value, human))
        }
        "profiles" => {
            let value = profiles(&cwd);
            let human = human_lines(&value);
            Ok((value, human))
        }
        "sessions" => {
            let state = load_state(state_dir)?;
            let mut filter = None;
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--agent" => filter = iter.next().map(String::as_str),
                    _ if arg.starts_with("--agent=") => filter = Some(&arg["--agent=".len()..]),
                    "--json" => {}
                    other => return Err(format!("unknown argument for sessions: {}\n{}", other, crate::config::USAGE)),
                }
            }
            let value = sessions(state_dir, &state, filter);
            let human = human_lines(&value);
            Ok((value, human))
        }
        "messages" => {
            let state = load_state(state_dir)?;
            let mut agent = None;
            let mut limit = None;
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--limit" => {
                        let raw = iter.next().ok_or_else(|| "missing value for --limit".to_string())?;
                        limit = Some(raw.parse::<usize>().map_err(|_| "invalid value for --limit".to_string())?);
                    }
                    "--json" => {}
                    other if other.starts_with('-') => return Err(format!("unknown argument for messages: {}", other)),
                    other => agent = Some(other.to_string()),
                }
            }
            let agent = agent.ok_or_else(|| "usage: ordust messages <agent> [--limit N] [--json]".to_string())?;
            let value = messages(state_dir, &state, &agent, limit)?;
            let human = value.as_array().map(|items| items.iter().map(|m| {
                let role = m.get("role").and_then(Value::as_str).unwrap_or("");
                let content = m.get("content").and_then(Value::as_str).unwrap_or("");
                let calls = m.get("tool_calls").and_then(Value::as_array).map(|c| c.iter()
                    .filter_map(|x| x.get("function").and_then(|f| f.get("name")).and_then(Value::as_str))
                    .collect::<Vec<_>>().join(", ")).unwrap_or_default();
                if calls.is_empty() { format!("{}: {}", role, content) } else { format!("{}: [{}] {}", role, calls, content) }
            }).collect::<Vec<_>>().join("\n")).unwrap_or_default();
            Ok((value, human))
        }
        "workspaces" => {
            let state = load_state(state_dir)?;
            let value = workspaces(&state);
            let human = value.as_array().map(|items| items.iter().map(|w| {
                let head = format!("{} {} {}",
                    w.get("id").and_then(Value::as_str).unwrap_or(""),
                    w.get("name").and_then(Value::as_str).unwrap_or(""),
                    w.get("path").and_then(Value::as_str).unwrap_or(""));
                let agents = w.get("agents").and_then(Value::as_array).map(|a| a.iter().map(|x| {
                    format!("  {} {} [{}]",
                        x.get("id").and_then(Value::as_str).unwrap_or(""),
                        x.get("name").and_then(Value::as_str).unwrap_or(""),
                        x.get("status").and_then(Value::as_str).unwrap_or(""))
                }).collect::<Vec<_>>().join("\n")).unwrap_or_default();
                if agents.is_empty() { head } else { format!("{}\n{}", head, agents) }
            }).collect::<Vec<_>>().join("\n")).unwrap_or_default();
            Ok((value, human))
        }
        "agents" => {
            let state = load_state(state_dir)?;
            let value = Value::Array(state.agents.iter()
                .map(|a| serde_json::to_value(a).unwrap_or(Value::Null)).collect());
            let human = human_lines(&value);
            Ok((value, human))
        }
        _ => Err(format!("unknown read command: {}", cmd)),
    }
}
