use super::Engine;
use crate::gui::model::context_menu::message_label;
use crate::state::append_session;
use crate::types::{EngineEvent, Message, Runtime, SessionInfo};
use crate::{load_session_history, save_state};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn read_messages(path: &Path) -> Vec<Message> {
    fs::read_to_string(path).ok().and_then(|raw| {
        raw.lines().rev().find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
    }).unwrap_or_default()
}

fn preview_of(messages: &[Message]) -> String {
    let text = messages.iter().find(|m| m.role == "user")
        .and_then(|m| m.content.as_deref())
        .unwrap_or("")
        .lines().next().unwrap_or("")
        .replace(['\r', '\n'], " ");
    crate::gui::model::shorten(text.trim(), 80)
}

fn sanitize(name: &str) -> String {
    let safe: String = name.chars().map(|c| {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }
    }).collect();
    let trimmed = safe.trim_matches('-');
    if trimmed.is_empty() { "agent".into() } else { trimmed.to_string() }
}

pub(crate) fn archive_and_reset_session(rt: &Arc<Runtime>, agent_id: &str) -> Result<String, String> {
    let raw = {
        let state = rt.state.lock().unwrap();
        state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.session_file.clone())
            .ok_or_else(|| format!("unknown agent {}", agent_id))?
    };
    let dir = rt.state_dir.join("sessions");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create sessions dir: {}", e))?;
    let fresh = dir.join(format!("{}.jsonl", agent_id));
    let path = Path::new(raw.trim());
    let current = if raw.trim().is_empty() {
        fresh.clone()
    } else if path.is_absolute() {
        path.to_path_buf()
    } else {
        dir.join(path.file_name().unwrap_or_default())
    };
    let mut archive_name = String::new();
    if current.exists() {
        let mut n = 1usize;
        loop {
            let candidate = format!("{}-{}.jsonl", agent_id, n);
            if !dir.join(&candidate).exists() {
                archive_name = candidate;
                break;
            }
            n += 1;
        }
        fs::rename(&current, dir.join(&archive_name))
            .map_err(|e| format!("cannot archive {}: {}", current.display(), e))?;
    }
    {
        let mut state = rt.state.lock().unwrap();
        if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
            a.session_file = fresh.display().to_string();
            a.prompt_tokens = 0;
            a.completion_tokens = 0;
            a.cached_tokens = 0;
            a.reported_cost = 0.0;
            a.last_tok_s = 0.0;
        }
    }
    rt.save_state()?;
    Ok(archive_name)
}

pub(crate) fn rollover_session(rt: &Arc<Runtime>, agent_id: &str, history: &[Message]) -> Result<String, String> {
    let archive = archive_and_reset_session(rt, agent_id)?;
    append_session(rt, agent_id, history);
    Ok(archive)
}

impl Engine {
    pub fn new_session(&self, agent_id: &str) -> Result<String, String> {
        let agent = self.rt.state.lock().unwrap().agents.iter().find(|a| a.id == agent_id).cloned()
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        if agent.status == "working" || agent.status == "blocked" || self.is_active(agent_id) {
            return Err(format!("agent {} is still active", agent_id));
        }
        archive_and_reset_session(&self.rt, agent_id)
    }

    pub fn list_sessions(&self, agent_id: &str) -> Result<Vec<SessionInfo>, String> {
        let state = self.rt.state.lock().unwrap();
        let agent = state.agents.iter().find(|a| a.id == agent_id)
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        let dir = self.rt.state_dir.join("sessions");
        let mut paths: Vec<PathBuf> = Vec::new();
        let add = |paths: &mut Vec<PathBuf>, p: PathBuf| {
            if !paths.contains(&p) { paths.push(p); }
        };
        let current = PathBuf::from(&agent.session_file);
        if !agent.session_file.is_empty() {
            add(&mut paths, if current.is_absolute() { current } else { dir.join(current) });
        }
        add(&mut paths, dir.join(format!("{}.jsonl", agent_id)));
        let prefix = format!("{}-", agent_id);
        let mut others: Vec<PathBuf> = fs::read_dir(&dir).ok().map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                p.extension().and_then(|s| s.to_str()) == Some("jsonl") && name.starts_with(&prefix)
            }).collect()).unwrap_or_default();
        others.sort();
        for path in others {
            add(&mut paths, path);
        }
        Ok(paths.into_iter().filter(|p| p.exists()).map(|p| {
            let messages = read_messages(&p);
            SessionInfo {
                file: p.display().to_string(),
                name: p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                messages: messages.len(),
                preview: preview_of(&messages),
            }
        }).collect())
    }

    pub fn use_session(&self, agent_id: &str, file: &str) -> Result<(), String> {
        let agent = self.rt.state.lock().unwrap().agents.iter().find(|a| a.id == agent_id).cloned()
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        if agent.status == "working" || agent.status == "blocked" || self.is_active(agent_id) {
            return Err(format!("agent {} is still active", agent_id));
        }
        let dir = self.rt.state_dir.join("sessions");
        let path = if Path::new(file).is_absolute() {
            PathBuf::from(file)
        } else {
            dir.join(file)
        };
        if !path.exists() || !path.starts_with(&dir) {
            return Err(format!("session {} not found", file));
        }
        let raw = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
        raw.lines().rev().find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
            .ok_or_else(|| format!("session {} has no valid snapshot", file))?;
        {
            let mut state = self.rt.state.lock().unwrap();
            if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
                a.session_file = path.display().to_string();
            }
            save_state(&self.rt.state_dir, &state)?;
        }
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("loaded session {}", file))));
        Ok(())
    }

    pub fn revert_before(&self, agent_id: &str, message_index: usize) -> Result<String, String> {
        let history = load_session_history(&self.rt.state_dir, agent_id);
        let agent = {
            let state = self.rt.state.lock().unwrap();
            state.agents.iter().find(|a| a.id == agent_id).cloned()
                .ok_or_else(|| format!("unknown agent {}", agent_id))?
        };
        if agent.status == "working" || agent.status == "blocked" || self.is_active(agent_id) {
            return Err(format!("agent {} is still active", agent.name));
        }
        let target = history.get(message_index)
            .ok_or_else(|| format!("message {} out of range", message_index))?;
        let label = message_label(target);
        let truncated = history[..message_index].to_vec();
        append_session(&self.rt, agent_id, &truncated);
        let notice = format!("reverted to before {}", label);
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(notice.clone())));
        Ok(notice)
    }

    pub fn rename(&self, agent_id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("agent name must not be empty".into());
        }
        let mut state = self.rt.state.lock().unwrap();
        let agent = state.agents.iter_mut().find(|a| a.id == agent_id)
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        agent.name = name.to_string();
        save_state(&self.rt.state_dir, &state)
    }

    fn export_history(&self, agent_id: &str, stem: &str, history: &[Message]) -> Result<PathBuf, String> {
        let mut md = format!("# {}\n", stem);
        for m in history {
            match m.role.as_str() {
                "system" => {}
                "tool" => {
                    md.push_str(&format!("\n## tool result: {}\n\n```\n{}\n```\n",
                        m.name.as_deref().unwrap_or("tool"), m.content.as_deref().unwrap_or("")));
                }
                role => {
                    if let Some(content) = m.content.as_deref().filter(|s| !s.is_empty()) {
                        md.push_str(&format!("\n## {}\n\n{}\n", role, content));
                    }
                    if let Some(calls) = &m.tool_calls {
                        for c in calls {
                            md.push_str(&format!("\n## tool call: {}\n\n```json\n{}\n```\n",
                                c.function.name, c.function.arguments));
                        }
                    }
                }
            }
        }
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let dir = self.rt.state_dir.join("exports");
        fs::create_dir_all(&dir).map_err(|e| format!("cannot create exports dir: {}", e))?;
        let path = dir.join(format!("{}-{}.md", sanitize(stem), ts));
        fs::write(&path, md).map_err(|e| format!("cannot write {}: {}", path.display(), e))?;
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("exported {}", path.display()))));
        Ok(path)
    }

    fn idle_agent(&self, agent_id: &str) -> Result<crate::Agent, String> {
        let agent = self.rt.state.lock().unwrap().agents.iter().find(|a| a.id == agent_id).cloned()
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        if agent.status == "working" || agent.status == "blocked" || self.is_active(agent_id) {
            return Err(format!("agent {} is still active", agent_id));
        }
        Ok(agent)
    }

    fn session_file(&self, file: &str) -> Result<PathBuf, String> {
        let dir = self.rt.state_dir.join("sessions");
        let path = if Path::new(file).is_absolute() {
            PathBuf::from(file)
        } else {
            dir.join(file)
        };
        if !path.exists() || !path.starts_with(&dir) {
            return Err(format!("session {} not found", file));
        }
        Ok(path)
    }

    pub fn export_markdown(&self, agent_id: &str) -> Result<PathBuf, String> {
        let agent = self.rt.state.lock().unwrap().agents.iter().find(|a| a.id == agent_id).cloned()
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        let history = load_session_history(&self.rt.state_dir, agent_id);
        self.export_history(agent_id, &agent.name, &history)
    }

    pub fn export_session(&self, agent_id: &str, file: &str) -> Result<PathBuf, String> {
        self.idle_agent(agent_id)?;
        let path = self.session_file(file)?;
        let raw = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
        let history = raw.lines().rev().find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
            .ok_or_else(|| format!("session {} has no valid snapshot", file))?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "session".into());
        self.export_history(agent_id, &stem, &history)
    }

    pub fn delete_session(&self, agent_id: &str, file: &str) -> Result<(), String> {
        let agent = self.idle_agent(agent_id)?;
        let path = self.session_file(file)?;
        let current = if Path::new(&agent.session_file).is_absolute() {
            PathBuf::from(&agent.session_file)
        } else {
            self.rt.state_dir.join("sessions").join(&agent.session_file)
        };
        if current == path {
            return Err(format!("cannot delete active session {}", file));
        }
        fs::remove_file(&path).map_err(|e| format!("cannot delete {}: {}", path.display(), e))?;
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("deleted session {}", file))));
        Ok(())
    }

    pub fn rename_session(&self, agent_id: &str, file: &str, new_name: &str) -> Result<String, String> {
        let agent = self.idle_agent(agent_id)?;
        let path = self.session_file(file)?;
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("session name must not be empty".into());
        }
        let base = sanitize(trimmed.trim_end_matches(".jsonl"));
        let dir = self.rt.state_dir.join("sessions");
        let id_prefix = sanitize(agent.id.as_str());
        let prefix = format!("{}-", id_prefix);
        let stem = if base == id_prefix || base.starts_with(&prefix) { base } else { format!("{}-{}", id_prefix, base) };
        let target = dir.join(format!("{}.jsonl", stem));
        if target == path {
            return Ok(target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        }
        if target.exists() {
            return Err(format!("session {} already exists", target.file_name().unwrap_or_default().to_string_lossy()));
        }
        fs::rename(&path, &target).map_err(|e| format!("cannot rename {}: {}", path.display(), e))?;
        let current = if Path::new(&agent.session_file).is_absolute() {
            PathBuf::from(&agent.session_file)
        } else {
            dir.join(&agent.session_file)
        };
        if current == path {
            let mut state = self.rt.state.lock().unwrap();
            if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
                a.session_file = target.display().to_string();
            }
            save_state(&self.rt.state_dir, &state)?;
        }
        let name = target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("renamed session to {}", name))));
        Ok(name)
    }
}
