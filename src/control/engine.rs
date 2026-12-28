use crate::{profiles, Engine};
use serde_json::{json, Value};
use std::path::Path;

fn arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("missing {}", key))
}

pub fn handle(engine: &Engine, state_dir: &Path, op: &str, args: &Value) -> Result<Value, String> {
    let _ = state_dir;
    match op {
        "status" => {
            let state = engine.rt.state.lock().unwrap();
            Ok(json!({
                "workspaces": state.workspaces.len(),
                "agents": state.agents.len(),
                "working": state.agents.iter().filter(|a| a.status == "working").count(),
                "blocked": state.agents.iter().filter(|a| a.status == "blocked").count(),
                "error": state.agents.iter().filter(|a| a.status == "error").count(),
            }))
        }
        "send" => {
            let agent_id = arg(args, "agent")?;
            let prompt = arg(args, "prompt")?;
            let started = engine.submit(agent_id, prompt)?;
            Ok(json!({"agent": agent_id, "queued": !started, "status": if started { "started" } else { "queued" }}))
        }
        "profile" => {
            let agent_id = arg(args, "agent")?;
            match args.get("profile").and_then(Value::as_str) {
                None => {
                    let state = engine.rt.state.lock().unwrap();
                    let agent = state.agents.iter().find(|a| a.id == agent_id)
                        .ok_or_else(|| format!("unknown agent {}", agent_id))?;
                    let cwd = Path::new(&agent.cwd);
                    Ok(json!({
                        "agent": agent_id,
                        "profile": agent.profile,
                        "source": profiles::resolve_profile_source(&agent.profile, cwd),
                        "description": profiles::profile_info(&agent.profile, cwd).description,
                    }))
                }
                Some(name) => {
                    engine.set_profile(agent_id, name)?;
                    Ok(json!({"agent": agent_id, "profile": name.trim().to_ascii_lowercase()}))
                }
            }
        }
        "model" => {
            let agent_id = arg(args, "agent")?;
            let raw = arg(args, "model")?;
            let model = if raw == "default" || raw == "reset" { None } else { Some(raw) };
            let effective = engine.set_model(agent_id, model)?;
            Ok(json!({"agent": agent_id, "model": effective}))
        }
        "workspace_add" => {
            let path = arg(args, "path")?;
            let agent = engine.add_workspace(Path::new(path))?;
            let name = args.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let Some(name) = name {
                engine.rename_workspace(&agent.workspace, name)?;
            }
            Ok(json!({"workspace": agent.workspace, "agent": agent.id, "name": name.unwrap_or(&agent.name)}))
        }
        "workspace_rename" => {
            let id = arg(args, "id")?;
            let name = arg(args, "name")?;
            let name = engine.rename_workspace(id, name)?;
            Ok(json!({"id": id, "name": name}))
        }
        "workspace_remove" => {
            let id = arg(args, "id")?;
            engine.remove_workspace(id)?;
            Ok(json!({"removed": id}))
        }
        "session_new" => {
            let agent_id = arg(args, "agent")?;
            let archived = engine.new_session(agent_id)?;
            Ok(json!({"agent": agent_id, "archived": archived}))
        }
        "session_use" => {
            let agent_id = arg(args, "agent")?;
            let file = arg(args, "session")?;
            engine.use_session(agent_id, file)?;
            Ok(json!({"agent": agent_id, "session": file}))
        }
        "session_rename" => {
            let agent_id = arg(args, "agent")?;
            let file = arg(args, "session")?;
            let name = arg(args, "name")?;
            let renamed = engine.rename_session(agent_id, file, name)?;
            Ok(json!({"agent": agent_id, "session": renamed}))
        }
        "session_delete" => {
            let agent_id = arg(args, "agent")?;
            let file = arg(args, "session")?;
            engine.delete_session(agent_id, file)?;
            Ok(json!({"agent": agent_id, "deleted": file}))
        }
        _ => Err(format!("unknown control op: {}", op)),
    }
}
