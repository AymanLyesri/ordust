use super::{agent_depth, events_push::EventPushSink, run_agent_queued};
use crate::state::{ensure_workspace, new_agent, reconcile_stale_status, reusable_agent, save_merged_state};
use crate::default_state_dir;
use crate::types::{AgentCtx, Config, EngineEvent, EventSink, IoEventSink, Runtime};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};

pub fn run_loop<W: Write, E: Write>(
    config: &Config,
    brief: &str,
    out: &mut W,
    err: &mut E,
) -> Result<(), String> {
    run_root(config, brief, "root", &default_state_dir(), out, err)
}

pub fn run_root<W: Write, E: Write>(
    config: &Config,
    brief: &str,
    name: &str,
    state_dir: &Path,
    out: &mut W,
    err: &mut E,
) -> Result<(), String> {
    run_root_with_parent(config, brief, name, state_dir, None, None, out, err)
}

pub fn run_root_with_parent<W: Write, E: Write>(
    config: &Config,
    brief: &str,
    name: &str,
    state_dir: &Path,
    parent_id: Option<&str>,
    profile: Option<&str>,
    out: &mut W,
    err: &mut E,
) -> Result<(), String> {
    run_root_with_identity(config, brief, name, state_dir, parent_id, profile, None, out, err)
}

pub fn run_root_with_identity<W: Write, E: Write>(
    config: &Config,
    brief: &str,
    name: &str,
    state_dir: &Path,
    parent_id: Option<&str>,
    profile: Option<&str>,
    agent_id: Option<&str>,
    out: &mut W,
    err: &mut E,
) -> Result<(), String> {
    let mut sink = IoEventSink { out, err };
    run_root_inner(config, brief, name, state_dir, parent_id, profile, agent_id, &mut sink).map(|_| ())
}

fn run_root_inner(
    config: &Config,
    brief: &str,
    name: &str,
    state_dir: &Path,
    parent_id: Option<&str>,
    profile: Option<&str>,
    agent_id: Option<&str>,
    sink: &mut dyn EventSink,
) -> Result<(String, String), String> {
    fs::create_dir_all(state_dir.join("sessions"))
        .map_err(|e| format!("cannot create sessions dir: {}", e))?;
    let cwd = std::env::current_dir().map_err(|e| format!("cannot get cwd: {}", e))?;
    let mut state = if crate::control::instance_info(state_dir).is_some() {
        crate::state::load_state(state_dir)?
    } else {
        reconcile_stale_status(state_dir)?
    };
    let agent_cwd = agent_id
        .and_then(|id| state.agents.iter().find(|a| a.id == id))
        .and_then(|a| fs::canonicalize(&a.cwd).ok())
        .unwrap_or_else(|| cwd.clone());
    let parent = parent_id.and_then(|id| state.agents.iter().find(|a| a.id == id).cloned());
    let ws = match &parent {
        Some(p) => state.workspaces.iter().find(|w| w.id == p.workspace).cloned()
            .unwrap_or_else(|| ensure_workspace(&mut state, &agent_cwd)),
        None => ensure_workspace(&mut state, &agent_cwd),
    };
    let parent_id = parent.as_ref().map(|p| p.id.clone());
    let mut agent = match agent_id.and_then(|id| state.agents.iter().find(|a| a.id == id)) {
        Some(existing) => existing.clone(),
        None => match reusable_agent(&state, parent_id.as_deref(), name, &ws.id, state_dir) {
            Some(existing) => existing.clone(),
            None => {
                let mut created = new_agent(&mut state, parent_id, name, &ws.id, &cwd, state_dir);
                created.profile = profile.filter(|p| crate::profiles::is_known_profile(p))
                    .unwrap_or(crate::profiles::DEFAULT_PROFILE).to_string();
                state.agents.push(created.clone());
                created
            }
        }
    };
    let cwd = agent_cwd;
    if crate::orchestration::runtime::is_paused(state_dir, &agent.id) {
        if let Some(existing) = state.agents.iter_mut().find(|a| a.id == agent.id) {
            existing.status = "paused".into();
        }
        let _ = crate::state::save_state(state_dir, &state);
        sink.emit(EngineEvent::Status("paused".into()));
        return Err(crate::orchestration::runtime::PAUSED.into());
    }
    agent.status = "working".into();
    agent.pid = Some(std::process::id());
    agent.pending_question = None;
    agent.pending_options.clear();
    agent.pending_approval = None;
    agent.parent_notified = false;
    if let Some(existing) = state.agents.iter_mut().find(|a| a.id == agent.id) {
        existing.clone_from(&agent);
    }
    let depth = agent_depth(&state, &agent);
    let owned = HashSet::from([agent.id.clone()]);
    save_merged_state(state_dir, &state, &owned)?;
    let runtime = Arc::new(Runtime {
        state: Mutex::new(state), config: config.clone(), state_dir: state_dir.to_path_buf(),
        events: None, asks: Mutex::new(HashMap::new()), ask_condvar: Condvar::new(),
        cancels: Mutex::new(HashMap::new()), active: Mutex::new(HashSet::new()), active_condvar: Condvar::new(),
        owned_agents: Mutex::new(owned),
    });
    let ctx = AgentCtx {
        id: agent.id.clone(), name: agent.name, profile: agent.profile, workspace: agent.workspace, cwd, depth,
    };
    let mut pushed = EventPushSink::new(&mut *sink, state_dir, &agent.id);
    let dir = state_dir.to_path_buf();
    let id = agent.id.clone();
    run_agent_queued(&runtime, &ctx, brief, &mut pushed, move || {
        crate::orchestration::runtime::take_queued(&dir, &id)
    }).map(|text| (text, agent.id))
}

struct JsonSink {
    tool_calls: usize,
    notices: Vec<String>,
}

impl EventSink for JsonSink {
    fn emit(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::ToolCall { .. } => self.tool_calls += 1,
            EngineEvent::Notice(n) => self.notices.push(n),
            _ => {}
        }
    }
}

pub fn run_root_json(config: &Config, brief: &str, name: &str, state_dir: &Path) -> serde_json::Value {
    run_root_json_with(config, brief, name, state_dir, None, None)
}

pub fn run_root_json_with(
    config: &Config, brief: &str, name: &str, state_dir: &Path,
    parent_id: Option<&str>, profile: Option<&str>,
) -> serde_json::Value {
    let mut sink = JsonSink { tool_calls: 0, notices: Vec::new() };
    let outcome = run_root_inner(config, brief, name, state_dir, parent_id, profile, None, &mut sink);
    let (result, agent_id) = match outcome {
        Ok((text, id)) => (Ok(text), Some(id)),
        Err(e) => (Err(e), None),
    };
    let usage = agent_id.as_deref()
        .and_then(|id| crate::load_state(state_dir).ok()
            .and_then(|state| state.agents.into_iter().find(|a| a.id == id)))
        .map(|a| (a.prompt_tokens, a.completion_tokens, a.cached_tokens, a.reported_cost))
        .unwrap_or((0, 0, 0, 0.0));
    serde_json::json!({
        "ok": result.is_ok(),
        "text": result.as_ref().ok(),
        "error": result.as_ref().err(),
        "agent_id": agent_id,
        "tool_calls": sink.tool_calls,
        "notices": sink.notices,
        "usage": {
            "prompt_tokens": usage.0,
            "completion_tokens": usage.1,
            "cached_tokens": usage.2,
            "reported_cost": usage.3
        }
    })
}

