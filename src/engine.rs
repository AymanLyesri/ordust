mod api;
mod approval;
mod compact;
pub(crate) mod http;
mod prompt;
mod sessions;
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
    fs::create_dir_all(state_dir.join("sessions"))
        .map_err(|e| format!("cannot create sessions dir: {}", e))?;
    let cwd = std::env::current_dir().map_err(|e| format!("cannot get cwd: {}", e))?;
    let mut state = reconcile_stale_status(state_dir)?;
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
        id: agent.id, name: agent.name, workspace: agent.workspace, cwd, depth: 0,
    };
    let mut sink = IoEventSink { out, err };
    run_agent(&runtime, &ctx, brief, &mut sink).map(|_| ())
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

pub fn load_session_history(state_dir: &Path, agent_id: &str) -> Vec<Message> {
    let path = crate::state::session_path(state_dir, agent_id);
    let Ok(raw) = fs::read_to_string(path) else { return Vec::new() };
    raw.lines().rev()
        .find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
        .unwrap_or_default()
}

pub fn run_agent_turn(rt: &Arc<Runtime>, agent: &Agent, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
    let depth = {
        let state = rt.state.lock().unwrap();
        agent_depth(&state, agent)
    };
    let ctx = AgentCtx {
        id: agent.id.clone(), name: agent.name.clone(), workspace: agent.workspace.clone(),
        cwd: PathBuf::from(&agent.cwd), depth,
    };
    run_agent(rt, &ctx, brief, sink)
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
    rt.active.lock().unwrap().insert(ctx.id.clone());
    let _guard = ActiveGuard(rt, &ctx.id);
    set_status(rt, &ctx.id, "working");
    sink.emit(EngineEvent::Status("working".into()));
    sink.emit(EngineEvent::UserPrompt(brief.into()));
    let result = agent_loop(rt, ctx, brief, sink);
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

fn agent_loop(rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
    let config = &rt.config;
    let cancel = rt.cancel_token(&ctx.id);
    let (ratio, model) = rt.state.lock().unwrap().agents.iter()
        .find(|a| a.id == ctx.id)
        .map(|a| (a.token_ratio.clamp(0.5, 2.0), a.model.clone().unwrap_or_else(|| config.model.clone())))
        .unwrap_or((1.0, config.model.clone()));
    let mut history = load_session_history(&rt.state_dir, &ctx.id);
    while history.first().is_some_and(|m| m.role == "system") {
        history.remove(0);
    }
    let sys = prompt::compose_system_prompt(rt, ctx);
    if !sys.is_empty() {
        history.insert(0, Message::new("system", Some(sys)));
    }
    history.push(Message::new("user", Some(brief.to_string())));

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
        if response.tool_calls.is_empty() {
            let text = if response.text.is_empty() { None } else { Some(response.text.clone()) };
            history.push(Message {
                tool_calls: Some(response.tool_calls.clone()),
                ..Message::new("assistant", text)
            });
            append_session(rt, &ctx.id, &history);
            return Ok(response.text);
        }
        let text = if response.text.is_empty() { None } else { Some(response.text) };
        history.push(Message {
            tool_calls: Some(response.tool_calls.clone()),
            ..Message::new("assistant", text)
        });
        let calls = response.tool_calls;
        if let Err(e) = execute_calls(rt, ctx, &mut history, &calls, &cancel, sink) {
            append_session(rt, &ctx.id, &history);
            return Err(e);
        }
        append_session(rt, &ctx.id, &history);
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
