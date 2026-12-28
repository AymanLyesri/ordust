mod api;
mod approval;
mod compact;
pub(crate) mod http;
mod prompt;
mod sessions;
mod targets;
mod verify;
mod workspaces;

pub use api::Engine;
pub use compact::{calibrate_ratio, compact_history, estimate_tokens, message_tokens_with_ratio};
pub use workspaces::{create_worktree_workspace, open_workspace_editor, remove_workspace, rename_workspace};
use approval::{check_approval, Approval};
use http::request;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use crate::default_state_dir;
use crate::state::{append_session, ensure_workspace, new_agent, reconcile_stale_status, save_state, set_idle, set_status};
use crate::tools::execute_tool;
use crate::pricing::estimate_cost;
use crate::types::{check_cancelled, Agent, AgentCtx, Config, EngineEvent, EventSink, IoEventSink, Message, Runtime, State, ToolCall, Usage};
use crate::MAX_DEPTH;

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
    let mut sink = IoEventSink { out, err };
    run_root_inner(config, brief, name, state_dir, &mut sink).map(|_| ())
}

fn run_root_inner(
    config: &Config,
    brief: &str,
    name: &str,
    state_dir: &Path,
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
    let ws = ensure_workspace(&mut state, &cwd);
    let agent = new_agent(&mut state, None, name, &ws.id, &cwd, state_dir);
    state.agents.push(agent.clone());
    save_state(state_dir, &state)?;
    let runtime = Arc::new(Runtime {
        state: Mutex::new(state), config: config.clone(), state_dir: state_dir.to_path_buf(),
        events: None, asks: Mutex::new(HashMap::new()), ask_condvar: Condvar::new(),
        cancels: Mutex::new(HashMap::new()), active: Mutex::new(HashSet::new()), active_condvar: Condvar::new(),
    });
    let ctx = AgentCtx {
        id: agent.id.clone(), name: agent.name, profile: agent.profile, workspace: agent.workspace, cwd, depth: 0,
    };
    run_agent(&runtime, &ctx, brief, sink).map(|text| (text, agent.id))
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
    let mut sink = JsonSink { tool_calls: 0, notices: Vec::new() };
    let outcome = run_root_inner(config, brief, name, state_dir, &mut sink);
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

pub fn create_workspace(state_dir: &Path, state: &mut State, dir: &Path) -> Result<Agent, String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create workspace dir {}: {}", dir.display(), e))?;
    fs::create_dir_all(state_dir.join("sessions"))
        .map_err(|e| format!("cannot create sessions dir: {}", e))?;
    let ws = ensure_workspace(state, dir);
    let name = ws.name.clone();
    let mut agent = new_agent(state, None, &name, &ws.id, dir, state_dir);
    agent.status = "idle".into();
    state.agents.push(agent.clone());
    save_state(state_dir, state)?;
    Ok(agent)
}

pub fn load_session_history_report(state_dir: &Path, agent_id: &str) -> (Vec<Message>, Option<String>) {
    let path = crate::state::session_path(state_dir, agent_id);
    let Ok(raw) = fs::read_to_string(&path) else { return (Vec::new(), None) };
    let mut invalid = 0usize;
    let mut last: Option<Vec<Message>> = None;
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Vec<Message>>(line) {
            Ok(messages) => last = Some(messages),
            Err(_) => invalid += 1,
        }
    }
    let warning = (invalid > 0).then(|| {
        if last.is_some() {
            format!("session file {} had {} corrupt line(s); using last valid snapshot", path.display(), invalid)
        } else {
            format!("session file {} is corrupt; starting empty history", path.display())
        }
    });
    (last.unwrap_or_default(), warning)
}

pub fn load_session_history(state_dir: &Path, agent_id: &str) -> Vec<Message> {
    load_session_history_report(state_dir, agent_id).0
}

pub fn run_agent_turn(rt: &Arc<Runtime>, agent: &Agent, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
    run_agent_turn_queued(rt, agent, brief, sink, || None)
}

pub(crate) fn run_agent_turn_queued(
    rt: &Arc<Runtime>, agent: &Agent, brief: &str, sink: &mut dyn EventSink,
    mut next_queued: impl FnMut() -> Option<String>,
) -> Result<String, String> {
    let depth = {
        let state = rt.state.lock().unwrap();
        agent_depth(&state, agent)
    };
    let ctx = AgentCtx {
        id: agent.id.clone(), name: agent.name.clone(), profile: agent.profile.clone(),
        workspace: agent.workspace.clone(), cwd: PathBuf::from(&agent.cwd), depth,
    };
    run_agent_queued(rt, &ctx, brief, sink, || next_queued())
}

fn agent_depth(state: &State, agent: &Agent) -> usize {
    let mut depth = 0;
    let mut parent = agent.parent_id.as_deref();
    while let Some(pid) = parent {
        depth += 1;
        if depth > MAX_DEPTH + 1 {
            break;
        }
        parent = state.agents.iter().find(|a| a.id == pid).and_then(|a| a.parent_id.as_deref());
    }
    depth
}

struct ActiveGuard<'a>(&'a Runtime, &'a str);
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        active.remove(self.1);
        self.0.active_condvar.notify_all();
    }
}

pub(crate) fn descendants(state: &State, root: &str) -> Vec<String> {
    let mut ids = vec![root.to_string()];
    let mut i = 0;
    while i < ids.len() {
        let parent = ids[i].clone();
        for a in &state.agents {
            if a.parent_id.as_deref() == Some(&parent) && !ids.contains(&a.id) {
                ids.push(a.id.clone());
            }
        }
        i += 1;
    }
    ids
}

pub(crate) fn run_agent(rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
    run_agent_queued(rt, ctx, brief, sink, || None)
}

fn run_agent_queued(
    rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink,
    mut next_queued: impl FnMut() -> Option<String>,
) -> Result<String, String> {
    rt.active.lock().unwrap().insert(ctx.id.clone());
    let _guard = ActiveGuard(rt, &ctx.id);
    set_status(rt, &ctx.id, "working");
    sink.emit(EngineEvent::Status("working".into()));
    sink.emit(EngineEvent::UserPrompt(brief.into()));
    let result = agent_loop(rt, ctx, brief, sink, || next_queued());
    if matches!(&result, Err(e) if e == crate::CANCELLED) {
        set_idle(rt, &ctx.id);
        sink.emit(EngineEvent::Status("idle".into()));
        sink.emit(EngineEvent::Error(crate::CANCELLED.into()));
        return result;
    }
    let status = if result.is_ok() { "done" } else { "error" };
    set_status(rt, &ctx.id, status);
    sink.emit(EngineEvent::Status(status.into()));
    match &result {
        Ok(text) => sink.emit(EngineEvent::Done(text.clone())),
        Err(e) => sink.emit(EngineEvent::Error(e.clone())),
    }
    result
}

fn agent_loop(
    rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink,
    mut next_queued: impl FnMut() -> Option<String>,
) -> Result<String, String> {
    let config = &rt.config;
    let cancel = rt.cancel_token(&ctx.id);
    let (ratio, model) = rt.state.lock().unwrap().agents.iter()
        .find(|a| a.id == ctx.id)
        .map(|a| (a.token_ratio.clamp(0.5, 2.0), a.model.clone().unwrap_or_else(|| config.model.clone())))
        .unwrap_or((1.0, config.model.clone()));
    let (mut history, session_warning) = load_session_history_report(&rt.state_dir, &ctx.id);
    if let Some(warning) = session_warning {
        sink.emit(EngineEvent::Notice(warning));
    }
    while history.first().is_some_and(|m| m.role == "system") {
        history.remove(0);
    }
    let sys = prompt::compose_system_prompt(rt, ctx);
    if !sys.is_empty() {
        history.insert(0, Message::new("system", Some(sys)));
    }
    history.push(Message::new("user", Some(brief.to_string())));
    let mut last_signature: Option<String> = None;
    let mut repeats = 0usize;
    let cost_limit = config.max_cost_usd.filter(|limit| *limit > 0.0);
    let mut warned_cost_75 = false;
    let mut warned_cost_90 = false;

    for _ in 0..config.max_turns {
        check_cancelled(&cancel)?;
        let (used, limit) = {
            let state = rt.state.lock().unwrap();
            let used = state.agents.iter().find(|a| a.id == ctx.id)
                .map(|a| a.prompt_tokens.saturating_add(a.completion_tokens))
                .unwrap_or(0);
            (used, config.max_session_tokens)
        };
        if limit > 0 && used >= limit {
            return Err(format!("token budget exceeded ({}/{} tokens); start a new session or raise max_session_tokens", used, limit));
        }
        if let Some(cost_limit) = cost_limit {
            let cost = rt.state.lock().unwrap().agents.iter()
                .find(|a| a.id == ctx.id)
                .map(|a| session_cost(config, a))
                .unwrap_or(0.0);
            if cost >= cost_limit {
                return Err(format!("cost budget exceeded (${:.4}/${:.4}); start a new session or raise max_cost_usd", cost, cost_limit));
            }
        }
        let (messages, comp_usage, compacted) = compact::compact_history(config, &model, &history, &cancel, ratio)?;
        if compacted {
            let removed = history.len() - messages.len();
            history = messages.clone();
            append_session(rt, &ctx.id, &history);
            sink.emit(EngineEvent::Notice(format!("compacted {} messages -> summary", removed)));
            if let Some(u) = comp_usage {
                record_usage(rt, &ctx.id, &[], "", Some(u), None);
            }
        }
        let started = Instant::now();
        let response = request(config, &model, &messages, sink, &cancel)?;
        let elapsed_ms = started.elapsed().as_millis();
        record_usage(rt, &ctx.id, &messages, &response.text, response.usage, Some(elapsed_ms));
        if let Some(cost_limit) = cost_limit {
            let cost = rt.state.lock().unwrap().agents.iter()
                .find(|a| a.id == ctx.id)
                .map(|a| session_cost(config, a))
                .unwrap_or(0.0);
            let ratio = cost / cost_limit;
            if ratio >= 0.75 {
                let pct = if ratio >= 0.9 && !warned_cost_90 {
                    warned_cost_90 = true;
                    Some(90)
                } else if !warned_cost_75 {
                    warned_cost_75 = true;
                    Some(75)
                } else {
                    None
                };
                if let Some(pct) = pct {
                    sink.emit(EngineEvent::Notice(format!(
                        "cost warning: {}% of max_cost_usd used (${:.4}/${:.4})",
                        pct, cost, cost_limit
                    )));
                }
            }
        }
        if response.tool_calls.is_empty() {
            let text = if response.text.is_empty() { None } else { Some(response.text.clone()) };
            history.push(Message {
                tool_calls: Some(response.tool_calls.clone()),
                ..Message::new("assistant", text)
            });
            append_session(rt, &ctx.id, &history);
            check_cancelled(&cancel)?;
            if let Some(next) = next_queued() {
                sink.emit(EngineEvent::UserPrompt(next.clone()));
                history.push(Message::new("user", Some(next)));
                append_session(rt, &ctx.id, &history);
                continue;
            }
            return Ok(response.text);
        }
        let text = if response.text.is_empty() { None } else { Some(response.text) };
        history.push(Message {
            tool_calls: Some(response.tool_calls.clone()),
            ..Message::new("assistant", text)
        });
        let calls = response.tool_calls;
        let signature = calls.iter()
            .map(|c| format!("{}:{}", c.function.name, c.function.arguments))
            .collect::<Vec<_>>().join("|");
        if last_signature.as_deref() == Some(signature.as_str()) {
            repeats += 1;
        } else {
            repeats = 1;
            last_signature = Some(signature);
        }
        if repeats >= 3 {
            let hint = "error: tool loop detected: repeated identical tool call; stopping";
            for call in &calls {
                sink.emit(EngineEvent::ToolResult { name: call.function.name.clone(), result: hint.into() });
                history.push(Message {
                    tool_call_id: Some(call.id.clone()),
                    name: Some(call.function.name.clone()),
                    ..Message::new("tool", Some(hint.into()))
                });
            }
            append_session(rt, &ctx.id, &history);
            let names = calls.iter().map(|c| c.function.name.as_str()).collect::<Vec<_>>().join(", ");
            return Err(format!("tool loop detected: repeated identical tool call ({})", names));
        }
        if let Err(e) = execute_calls(rt, ctx, &mut history, &calls, &cancel, sink) {
            append_session(rt, &ctx.id, &history);
            return Err(e);
        }
        append_session(rt, &ctx.id, &history);
        check_cancelled(&cancel)?;
        if let Some(next) = next_queued() {
            sink.emit(EngineEvent::UserPrompt(next.clone()));
            history.push(Message::new("user", Some(next)));
            append_session(rt, &ctx.id, &history);
        }
    }
    Err(format!("max turns exceeded ({})", config.max_turns))
}

fn cancel_tail(calls: &[ToolCall], history: &mut Vec<Message>, sink: &mut dyn EventSink) {
    for call in calls {
        sink.emit(EngineEvent::ToolResult { name: call.function.name.clone(), result: "cancelled".into() });
        history.push(Message {
            tool_call_id: Some(call.id.clone()),
            name: Some(call.function.name.clone()),
            ..Message::new("tool", Some("cancelled".into()))
        });
    }
}

fn execute_calls(
    rt: &Arc<Runtime>,
    ctx: &AgentCtx,
    history: &mut Vec<Message>,
    calls: &[ToolCall],
    cancel: &AtomicBool,
    sink: &mut dyn EventSink,
) -> Result<(), String> {
    for (idx, call) in calls.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            cancel_tail(&calls[idx..], history, sink);
            return Err(crate::CANCELLED.into());
        }
        sink.emit(EngineEvent::ToolCall { name: call.function.name.clone(), arguments: call.function.arguments.clone() });
        let result = match check_approval(&call.function.name, &call.function.arguments, rt, ctx, cancel) {
            Approval::Proceed => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute_tool(&call.function.name, &call.function.arguments, rt, ctx, cancel)
            })).unwrap_or_else(|_| format!("error: tool {} panicked", call.function.name)),
            Approval::Result(result) => result,
            Approval::Cancelled => {
                cancel_tail(&calls[idx..], history, sink);
                return Err(crate::CANCELLED.into());
            }
        };
        sink.emit(EngineEvent::ToolResult { name: call.function.name.clone(), result: result.clone() });
        history.push(Message {
            tool_call_id: Some(call.id.clone()),
            name: Some(call.function.name.clone()),
            ..Message::new("tool", Some(result))
        });
        if cancel.load(Ordering::SeqCst) {
            cancel_tail(&calls[idx + 1..], history, sink);
            return Err(crate::CANCELLED.into());
        }
    }
    Ok(())
}

pub fn tok_per_s(tokens: u64, elapsed_ms: u128) -> f32 {
    if elapsed_ms == 0 {
        return 0.0;
    }
    let rate = tokens as f32 * 1000.0 / elapsed_ms as f32;
    if !rate.is_finite() {
        return 0.0;
    }
    rate.clamp(0.0, 9999.0)
}

fn record_usage(rt: &Arc<Runtime>, agent_id: &str, messages: &[Message], text: &str, usage: Option<Usage>, elapsed_ms: Option<u128>) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
        let ratio = a.token_ratio.clamp(0.5, 2.0);
        let prompt = usage.as_ref().and_then(|u| u.prompt_tokens)
            .unwrap_or_else(|| estimate_tokens(messages, ratio) as u64);
        let completion = usage.as_ref().and_then(|u| u.completion_tokens)
            .unwrap_or_else(|| message_tokens_with_ratio(&Message::new("assistant", Some(text.to_string())), ratio) as u64);
        if let Some(actual) = usage.as_ref().and_then(|u| u.prompt_tokens) {
            a.token_ratio = calibrate_ratio(estimate_tokens(messages, 1.0), actual, ratio);
        }
        a.prompt_tokens = a.prompt_tokens.saturating_add(prompt);
        a.completion_tokens = a.completion_tokens.saturating_add(completion);
        a.cached_tokens = a.cached_tokens.saturating_add(usage.as_ref().and_then(|u| u.cached_tokens).unwrap_or(0));
        if let Some(cost) = usage.as_ref().and_then(|u| u.reported_cost) {
            if cost.is_finite() && cost >= 0.0 {
                a.reported_cost += cost;
            }
        }
        if let Some(ms) = elapsed_ms {
            a.last_tok_s = tok_per_s(completion, ms);
        }
    }
    let _ = save_state(&rt.state_dir, &state);
}

fn session_cost(config: &Config, agent: &Agent) -> f64 {
    if agent.reported_cost > 0.0 {
        return agent.reported_cost;
    }
    let model = agent.model.as_deref().unwrap_or(&config.model);
    estimate_cost(config.pricing.get(model), agent.prompt_tokens, agent.completion_tokens).unwrap_or(0.0)
}
