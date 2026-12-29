use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use crate::types::{Agent, Message, PendingApproval, Runtime, State, Workspace};

static NEXT_AGENT: AtomicU64 = AtomicU64::new(1);

pub fn default_state_dir() -> PathBuf {
    std::env::var_os("ORDUST_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join(".local/state/ordust"))
}

pub fn load_state(state_dir: &Path) -> Result<State, String> {
    load_state_mode(state_dir, false)
}

fn load_state_mode(state_dir: &Path, quarantine: bool) -> Result<State, String> {
    let path = state_dir.join("state.json");
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<State>(&raw) {
            Ok(state) => Ok(state),
            Err(e) => {
                let mut outcome = "ignoring corrupt file".to_string();
                if quarantine {
                    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                    let backup = state_dir.join(format!("state.json.corrupt.{}", stamp));
                    if fs::rename(&path, &backup).is_ok() {
                        outcome = format!("moved to {}", backup.display());
                    }
                }
                eprintln!("warning: cannot parse {}: {}; {}", path.display(), e, outcome);
                Ok(State::default())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(format!("cannot read {}: {}", path.display(), e)),
    }
}

pub fn reconcile_stale_status(state_dir: &Path) -> Result<State, String> {
    let mut state = load_state_mode(state_dir, true)?;
    let mut dirty = false;
    for agent in &mut state.agents {
        if agent.status == "working" && agent_run_alive(agent) {
            continue;
        }
        if agent.status == "working" || agent.status == "blocked" {
            agent.status = "idle".into();
            agent.pending_question = None;
            agent.pending_options.clear();
            agent.pending_approval = None;
            dirty = true;
            repair_orphan_session(state_dir, &agent.id)?;
        }
    }
    if dirty {
        save_state(state_dir, &state)?;
    }
    Ok(state)
}

pub fn merge_external_state(local: &mut State, disk: &State, local_active: &HashSet<String>) -> bool {
    let mut changed = false;
    for dw in &disk.workspaces {
        if let Some(lw) = local.workspaces.iter_mut().find(|w| w.id == dw.id) {
            if serde_json::to_value(&*lw).ok() != serde_json::to_value(dw).ok() {
                lw.clone_from(dw);
                changed = true;
            }
        } else {
            local.workspaces.push(dw.clone());
            changed = true;
        }
    }
    for da in &disk.agents {
        if local_active.contains(&da.id) {
            continue;
        }
        if let Some(la) = local.agents.iter_mut().find(|a| a.id == da.id) {
            if serde_json::to_value(&*la).ok() != serde_json::to_value(da).ok() {
                la.clone_from(da);
                changed = true;
            }
        } else {
            local.agents.push(da.clone());
            changed = true;
        }
    }
    let before = local.agents.len();
    local.agents.retain(|a| local_active.contains(&a.id) || disk.agents.iter().any(|da| da.id == a.id));
    changed |= local.agents.len() != before;
    changed
}

pub fn session_path(state_dir: &Path, agent_id: &str) -> PathBuf {
    if let Ok(state) = load_state(state_dir) {
        if let Some(a) = state.agents.iter().find(|a| a.id == agent_id) {
            let p = PathBuf::from(&a.session_file);
            if !a.session_file.is_empty() && (p.is_absolute() || p.starts_with(state_dir)) {
                return p;
            }
        }
    }
    state_dir.join("sessions").join(format!("{}.jsonl", agent_id))
}

fn repair_orphan_session(state_dir: &Path, agent_id: &str) -> Result<(), String> {
    let path = session_path(state_dir, agent_id);
    let Ok(raw) = fs::read_to_string(&path) else { return Ok(()) };
    let Some(mut history) = raw.lines().rev()
        .find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok()) else { return Ok(()) };
    let mut unanswered = Vec::new();
    for m in &history {
        if let Some(calls) = &m.tool_calls {
            for c in calls {
                if !history.iter().any(|t| t.role == "tool" && t.tool_call_id.as_deref() == Some(c.id.as_str())) {
                    unanswered.push((c.id.clone(), c.function.name.clone()));
                }
            }
        }
    }
    if unanswered.is_empty() {
        return Ok(());
    }
    for (id, name) in unanswered {
        let content = if name == "ask_user" { "user did not reply (interrupted)" } else { "denied by user (interrupted)" };
        history.push(Message {
            role: "tool".into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(id),
            name: Some(name),
            reasoning: None,
            images: None,
        });
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)
        .map_err(|e| format!("cannot open {}: {}", path.display(), e))?;
    let line = serde_json::to_string(&history).map_err(|e| format!("serialize session: {}", e))?;
    writeln!(file, "{}", line).map_err(|e| format!("write session: {}", e))
}

pub fn save_state(state_dir: &Path, state: &State) -> Result<(), String> {
    fs::create_dir_all(state_dir).map_err(|e| format!("cannot create state dir {}: {}", state_dir.display(), e))?;
    let tmp = state_dir.join(format!("state.json.tmp.{}.{}", std::process::id(), NEXT_AGENT.fetch_add(1, Ordering::Relaxed)));
    fs::write(&tmp, serde_json::to_string_pretty(state).map_err(|e| format!("serialize state: {}", e))?)
        .map_err(|e| format!("write state: {}", e))?;
    fs::rename(&tmp, state_dir.join("state.json")).map_err(|e| format!("rename state: {}", e))
}

pub(crate) fn save_merged_state(state_dir: &Path, snapshot: &State, owned: &HashSet<String>) -> Result<(), String> {
    let lock = fs::OpenOptions::new().create(true).write(true).open(state_dir.join("state.json.lock"))
        .map_err(|e| format!("cannot lock state: {}", e))?;
    lock.lock().map_err(|e| format!("cannot lock state: {}", e))?;
    let mut disk = fs::read_to_string(state_dir.join("state.json")).ok()
        .and_then(|raw| serde_json::from_str::<State>(&raw).ok())
        .unwrap_or_else(|| snapshot.clone());
    for a in &snapshot.agents {
        if owned.contains(&a.id) {
            if let Some(existing) = disk.agents.iter_mut().find(|x| x.id == a.id) {
                existing.clone_from(a);
            } else {
                disk.agents.push(a.clone());
            }
        }
    }
    for w in &snapshot.workspaces {
        if !disk.workspaces.iter().any(|x| x.id == w.id) {
            disk.workspaces.push(w.clone());
        }
    }
    let result = save_state(state_dir, &disk);
    let _ = lock.unlock();
    result
}

pub fn ensure_workspace(state: &mut State, cwd: &Path) -> Workspace {
    let path = cwd.to_string_lossy().into_owned();
    if let Some(ws) = state.workspaces.iter().find(|w| w.path == path) {
        return ws.clone();
    }
    let name = cwd.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
    let ws = Workspace { id: format!("w{}", state.workspaces.len() + 1), name, path, system_prompt: None, acceptance_cmd: None, verify: None };
    state.workspaces.push(ws.clone());
    ws
}

pub fn format_tree(state: &State) -> String {
    let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate().collect();
    indexed.sort_by_key(|(i, a)| (a.created, *i));
    fn visit(parent: Option<&str>, depth: usize, indexed: &[(usize, &Agent)], lines: &mut Vec<String>) {
        for (_, a) in indexed.iter().filter(|(_, a)| a.parent_id.as_deref() == parent) {
            lines.push(format!("{}{} [{}] {}", "  ".repeat(depth), a.name, a.status, a.cwd));
            visit(Some(&a.id), depth + 1, indexed, lines);
        }
    }
    let mut lines = Vec::new();
    visit(None, 0, &indexed, &mut lines);
    lines.join("\n")
}

fn next_created(state: &State) -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    state.agents.iter().map(|a| a.created).max().unwrap_or(0).max(now).saturating_add(1)
}

fn agent_pid_from_id(id: &str) -> Option<u32> {
    id.split_once('-')?.0.strip_prefix('a')?.parse().ok()
}

pub fn agent_run_alive(agent: &Agent) -> bool {
    agent_pid_from_id(&agent.id)
        .is_some_and(|pid| crate::orchestration::registry::pid_matches(pid, &agent.name))
}

pub(crate) fn reusable_agent<'a>(
    state: &'a State,
    parent_id: Option<&str>,
    name: &str,
    workspace: &str,
    state_dir: &Path,
) -> Option<&'a Agent> {
    state.agents.iter()
        .filter(|a| {
            a.name == name
                && a.workspace == workspace
                && a.parent_id.as_deref() == parent_id
                && (matches!(a.status.as_str(), "idle" | "done" | "error" | "blocked")
                    || (a.status == "working" && !agent_run_alive(a)))
                && !a.session_file.is_empty()
                && {
                    let p = PathBuf::from(&a.session_file);
                    let expected = state_dir.join("sessions").join(format!("{}.jsonl", a.id));
                    p == expected || (p.is_absolute() && p.starts_with(state_dir.join("sessions")))
                }
        })
        .max_by_key(|a| a.created)
}

pub(crate) fn new_agent(state: &mut State, parent_id: Option<String>, name: &str, workspace: &str, cwd: &Path, state_dir: &Path) -> Agent {
    let id = format!("a{}-{}", std::process::id(), NEXT_AGENT.fetch_add(1, Ordering::Relaxed));
    Agent {
        id: id.clone(),
        name: name.to_string(),
        parent_id,
        workspace: workspace.to_string(),
        cwd: cwd.to_string_lossy().into_owned(),
        status: "working".into(),
        session_file: state_dir.join("sessions").join(format!("{}.jsonl", id)).to_string_lossy().into_owned(),
        created: next_created(state),
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None,
        pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0,
        profile: crate::profiles::DEFAULT_PROFILE.into(),
        parent_notified: false,
    }
}

pub(crate) fn set_blocked(rt: &Runtime, id: &str, question: &str, options: Vec<String>) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == id) {
        a.status = "blocked".into();
        a.pending_question = Some(question.to_string());
        a.pending_options = options;
        a.pending_approval = None;
    }
    drop(state);
    let _ = rt.save_state();
}

pub(crate) fn set_blocked_approval(rt: &Runtime, id: &str, approval: &PendingApproval) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == id) {
        a.status = "blocked".into();
        a.pending_approval = Some(approval.clone());
        a.pending_question = None;
        a.pending_options.clear();
    }
    drop(state);
    let _ = rt.save_state();
}

pub(crate) fn set_idle(rt: &Runtime, id: &str) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == id) {
        a.status = "idle".into();
        a.pending_question = None;
        a.pending_options.clear();
        a.pending_approval = None;
    }
    drop(state);
    let _ = rt.save_state();
}

pub(crate) fn set_status(rt: &Runtime, id: &str, status: &str) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == id) {
        a.status = status.to_string();
        a.pending_question = None;
        a.pending_options.clear();
        a.pending_approval = None;
    }
    drop(state);
    let _ = rt.save_state();
}

pub(crate) fn append_session(rt: &Runtime, agent_id: &str, history: &[Message]) {
    let path = session_path(&rt.state_dir, agent_id);
    let _ = fs::create_dir_all(path.parent().unwrap());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        if let Ok(line) = serde_json::to_string(history) {
            let _ = writeln!(f, "{}", line);
            let _ = f.flush();
        }
    }
}
