use crate::cli::read::read_snapshot;
use crate::cli::{config_path, config_value};
use crate::control;
use crate::state::{load_state, save_state};
use crate::types::{Agent, State};
use crate::{create_workspace, profiles};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn arg_at<'a>(args: &'a [String], index: usize, usage: &'a str) -> Result<&'a str, String> {
    args.get(index)
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| usage.to_string())
}

fn build(cmd: &str, args: &[String]) -> Result<(String, Value), String> {
    match cmd {
        "send" => {
            let agent = arg_at(args, 0, "usage: ordust send <agent> <prompt>")?;
            let prompt = args[1..].join(" ").trim().to_string();
            if prompt.is_empty() {
                return Err("usage: ordust send <agent> <prompt>".into());
            }
            Ok(("send".into(), json!({"agent": agent, "prompt": prompt})))
        }
        "profile" => {
            let agent = arg_at(args, 0, "usage: ordust profile <agent> [name]")?;
            let mut payload = json!({"agent": agent});
            if let Some(name) = args.get(1) {
                payload["profile"] = Value::String(name.clone());
            }
            Ok(("profile".into(), payload))
        }
        "model" => {
            let agent = arg_at(args, 0, "usage: ordust model <agent> <model|default>")?;
            let model = arg_at(args, 1, "usage: ordust model <agent> <model|default>")?;
            Ok(("model".into(), json!({"agent": agent, "model": model})))
        }
        "workspace" => {
            let sub = arg_at(args, 0, "usage: ordust workspace <add|rename|remove> ...")?;
            match sub {
                "add" => {
                    let path = arg_at(args, 1, "usage: ordust workspace add <path> [--name NAME]")?;
                    let mut payload = json!({"path": path});
                    if let Some(pos) = args.iter().position(|a| a == "--name") {
                        let name = args.get(pos + 1).ok_or_else(|| "missing value for --name".to_string())?;
                        payload["name"] = Value::String(name.clone());
                    }
                    Ok(("workspace_add".into(), payload))
                }
                "rename" => Ok(("workspace_rename".into(), json!({
                    "id": arg_at(args, 1, "usage: ordust workspace rename <id> <name>")?,
                    "name": arg_at(args, 2, "usage: ordust workspace rename <id> <name>")?,
                }))),
                "remove" => Ok(("workspace_remove".into(), json!({
                    "id": arg_at(args, 1, "usage: ordust workspace remove <id>")?,
                }))),
                other => Err(format!("unknown workspace subcommand: {}\n{}", other, crate::config::USAGE)),
            }
        }
        "session" => {
            let sub = arg_at(args, 0, "usage: ordust session <new|use|rename|delete> ...")?;
            match sub {
                "new" => Ok(("session_new".into(), json!({
                    "agent": arg_at(args, 1, "usage: ordust session new <agent>")?,
                }))),
                "use" => Ok(("session_use".into(), json!({
                    "agent": arg_at(args, 1, "usage: ordust session use <agent> <session>")?,
                    "session": arg_at(args, 2, "usage: ordust session use <agent> <session>")?,
                }))),
                "rename" => Ok(("session_rename".into(), json!({
                    "agent": arg_at(args, 1, "usage: ordust session rename <agent> <session> <name>")?,
                    "session": arg_at(args, 2, "usage: ordust session rename <agent> <session> <name>")?,
                    "name": arg_at(args, 3, "usage: ordust session rename <agent> <session> <name>")?,
                }))),
                "delete" => Ok(("session_delete".into(), json!({
                    "agent": arg_at(args, 1, "usage: ordust session delete <agent> <session>")?,
                    "session": arg_at(args, 2, "usage: ordust session delete <agent> <session>")?,
                }))),
                other => Err(format!("unknown session subcommand: {}\n{}", other, crate::config::USAGE)),
            }
        }
        _ => Err(format!("unknown write command: {}", cmd)),
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("missing {}", key))
}

fn agent_mut<'a>(state: &'a mut State, id: &str) -> Result<&'a mut Agent, String> {
    state.agents.iter_mut().find(|a| a.id == id)
        .ok_or_else(|| format!("unknown agent {}", id))
}

fn idle_agent(state: &State, id: &str) -> Result<Agent, String> {
    let agent = state.agents.iter().find(|a| a.id == id)
        .ok_or_else(|| format!("unknown agent {}", id))?;
    if agent.status == "working" || agent.status == "blocked" {
        return Err(format!("agent {} is still active", id));
    }
    Ok(agent.clone())
}

fn canonical_session(state_dir: &Path, path: &Path) -> Result<PathBuf, String> {
    let dir = fs::canonicalize(state_dir.join("sessions"))
        .map_err(|_| "sessions directory not found".to_string())?;
    let canon = fs::canonicalize(path)
        .map_err(|_| "session not found".to_string())?;
    if canon.parent() != Some(dir.as_path()) {
        return Err("session path escapes sessions directory".into());
    }
    Ok(canon)
}

fn session_path(state_dir: &Path, file: &str) -> Result<PathBuf, String> {
    let bad = file.is_empty()
        || file.contains(['/', '\\']) || file.contains("..")
        || Path::new(file).is_absolute();
    if bad {
        return Err(format!("session {} not found", file));
    }
    canonical_session(state_dir, &state_dir.join("sessions").join(file))
        .map_err(|_| format!("session {} not found", file))
}

fn sanitize(name: &str) -> String {
    let safe: String = name.chars().map(|c| {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }
    }).collect();
    let trimmed = safe.trim_matches('-');
    if trimmed.is_empty() { "agent".into() } else { trimmed.to_string() }
}

fn fallback(state_dir: &Path, op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "profile" => {
            let id = str_arg(args, "agent")?;
            let mut state = load_state(state_dir)?;
            let name = match args.get("profile").and_then(Value::as_str) {
                Some(raw) => {
                    let lower = raw.trim().to_ascii_lowercase();
                    if !profiles::is_known_profile(&lower) {
                        return Err(format!("error: unknown profile {}", raw.trim()));
                    }
                    agent_mut(&mut state, id)?.profile = lower.clone();
                    save_state(state_dir, &state)?;
                    lower
                }
                None => state.agents.iter().find(|a| a.id == id)
                    .ok_or_else(|| format!("unknown agent {}", id))?.profile.clone(),
            };
            let agent = state.agents.iter().find(|a| a.id == id).unwrap();
            let cwd = Path::new(&agent.cwd);
            Ok(json!({
                "agent": id,
                "profile": name,
                "source": profiles::resolve_profile_source(&name, cwd),
                "description": profiles::profile_info(&name, cwd).description,
            }))
        }
        "model" => {
            let id = str_arg(args, "agent")?;
            let raw = str_arg(args, "model")?;
            let model = if raw == "default" || raw == "reset" { None } else { Some(raw.to_string()) };
            let mut state = load_state(state_dir)?;
            agent_mut(&mut state, id)?.model = model;
            save_state(state_dir, &state)?;
            let configured = config_value(&config_path())
                .and_then(|v| v.get("model").and_then(Value::as_str).map(String::from));
            let effective = raw_model_or(configured, raw);
            Ok(json!({"agent": id, "model": effective}))
        }
        "workspace_add" => {
            let path = str_arg(args, "path")?;
            let mut state = load_state(state_dir)?;
            let agent = create_workspace(state_dir, &mut state, Path::new(path))?;
            let name = args.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let Some(name) = name {
                if let Some(ws) = state.workspaces.iter_mut().find(|w| w.id == agent.workspace) {
                    ws.name = name.to_string();
                }
                save_state(state_dir, &state)?;
            }
            Ok(json!({"workspace": agent.workspace, "agent": agent.id, "name": name.unwrap_or(&agent.name)}))
        }
        "workspace_rename" => {
            let id = str_arg(args, "id")?;
            let name = crate::rename_workspace(state_dir, id, str_arg(args, "name")?)?;
            Ok(json!({"id": id, "name": name}))
        }
        "workspace_remove" => {
            let id = str_arg(args, "id")?;
            let mut state = load_state(state_dir)?;
            if !state.workspaces.iter().any(|w| w.id == id) {
                return Err(format!("unknown workspace {}", id));
            }
            let attached = state.agents.iter().filter(|a| a.workspace == id).count();
            if attached > 0 {
                return Err(format!(
                    "workspace {} has {} attached agent(s); removing its subtree requires a running ordust GUI",
                    id, attached
                ));
            }
            state.workspaces.retain(|w| w.id != id);
            save_state(state_dir, &state)?;
            Ok(json!({"removed": id}))
        }
        "session_new" => {
            let id = str_arg(args, "agent")?;
            let mut state = load_state(state_dir)?;
            idle_agent(&state, id)?;
            let dir = state_dir.join("sessions");
            fs::create_dir_all(&dir).map_err(|e| format!("cannot create sessions dir: {}", e))?;
            let fresh = dir.join(format!("{}.jsonl", id));
            let current = {
                let a = state.agents.iter().find(|a| a.id == id).unwrap();
                if a.session_file.is_empty() {
                    fresh.clone()
                } else {
                    canonical_session(state_dir, Path::new(&a.session_file))?
                }
            };
            let mut archived = String::new();
            if current.exists() {
                let mut n = 1usize;
                loop {
                    let candidate = format!("{}-{}.jsonl", id, n);
                    if !dir.join(&candidate).exists() {
                        archived = candidate;
                        break;
                    }
                    n += 1;
                }
                fs::rename(&current, dir.join(&archived))
                    .map_err(|e| format!("cannot archive {}: {}", current.display(), e))?;
            }
            agent_mut(&mut state, id)?.session_file = fresh.display().to_string();
            save_state(state_dir, &state)?;
            Ok(json!({"agent": id, "archived": archived}))
        }
        "session_use" => {
            let id = str_arg(args, "agent")?;
            let file = str_arg(args, "session")?;
            let mut state = load_state(state_dir)?;
            idle_agent(&state, id)?;
            let path = session_path(state_dir, file)?;
            read_snapshot(&path).ok_or_else(|| format!("session {} has no valid snapshot", file))?;
            agent_mut(&mut state, id)?.session_file = path.display().to_string();
            save_state(state_dir, &state)?;
            Ok(json!({"agent": id, "session": file}))
        }
        "session_rename" => {
            let id = str_arg(args, "agent")?;
            let file = str_arg(args, "session")?;
            let new_name = str_arg(args, "name")?;
            let mut state = load_state(state_dir)?;
            let agent = idle_agent(&state, id)?;
            let path = session_path(state_dir, file)?;
            let base = sanitize(new_name.trim_end_matches(".jsonl"));
            let prefix = format!("{}-", sanitize(&id));
            let stem = if base == sanitize(&id) || base.starts_with(&prefix) {
                base
            } else {
                format!("{}-{}", sanitize(&id), base)
            };
            let dir = fs::canonicalize(state_dir.join("sessions"))
                .map_err(|_| "sessions directory not found".to_string())?;
            let target = dir.join(format!("{}.jsonl", stem));
            if target == path {
                return Ok(json!({"agent": id, "session": file}));
            }
            if target.exists() {
                return Err(format!("session {} already exists", stem));
            }
            fs::rename(&path, &target).map_err(|e| format!("cannot rename {}: {}", path.display(), e))?;
            if Path::new(&agent.session_file) == path {
                agent_mut(&mut state, id)?.session_file = target.display().to_string();
            }
            save_state(state_dir, &state)?;
            Ok(json!({"agent": id, "session": target.file_name().unwrap_or_default().to_string_lossy()}))
        }
        "session_delete" => {
            let id = str_arg(args, "agent")?;
            let file = str_arg(args, "session")?;
            let state = load_state(state_dir)?;
            let agent = idle_agent(&state, id)?;
            let path = session_path(state_dir, file)?;
            let current = canonical_session(state_dir, Path::new(&agent.session_file))?;
            if current == path {
                return Err(format!("cannot delete active session {}", file));
            }
            fs::remove_file(&path).map_err(|e| format!("cannot delete {}: {}", path.display(), e))?;
            Ok(json!({"agent": id, "deleted": file}))
        }
        _ => Err(format!("unknown control op: {}", op)),
    }
}

fn raw_model_or(configured: Option<String>, raw: &str) -> String {
    if raw == "default" || raw == "reset" {
        configured.unwrap_or_else(|| "default".into())
    } else {
        raw.to_string()
    }
}

pub fn run(cmd: &str, args: &[String], state_dir: &Path) -> Result<Value, String> {
    let (op, payload) = build(cmd, args)?;
    match control::request(state_dir, &op, payload.clone()) {
        Ok(data) => return Ok(data),
        Err(err) => {
            if control::instance_info(state_dir).is_some() {
                return Err(err);
            }
            if op == "send" {
                return Err(format!(
                    "send requires a running ordust GUI for {} (start `ordust` first)",
                    state_dir.display()
                ));
            }
            fallback(state_dir, &op, &payload)
        }
    }
}
