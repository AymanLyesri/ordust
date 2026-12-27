mod compact;
mod http;

use compact::{compact_history, message_tokens};
use http::request;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use crate::default_state_dir;
use crate::state::{append_session, ensure_workspace, new_agent, reconcile_stale_status, save_state, set_status};
use crate::tools::execute_tool;
use crate::types::{Agent, AgentCtx, ChannelEventSink, Config, EngineEvent, EventSink, IoEventSink, Message, Runtime, State, Usage};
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
    let path = state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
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

#[derive(Default)]
struct QueueState {
    pending: HashMap<String, VecDeque<String>>,
    active: HashSet<String>,
}

pub struct Engine {
    pub rt: Arc<Runtime>,
    tx: mpsc::Sender<(String, EngineEvent)>,
    queue: Arc<Mutex<QueueState>>,
}

impl Engine {
    pub fn new(config: Config, state: State, state_dir: PathBuf) -> (Self, mpsc::Receiver<(String, EngineEvent)>) {
        let (tx, rx) = mpsc::channel();
        let rt = Arc::new(Runtime {
            state: Mutex::new(state), config, state_dir, events: Some(tx.clone()),
            asks: Mutex::new(HashMap::new()), ask_condvar: Condvar::new(),
        });
        (Self { rt, tx, queue: Arc::new(Mutex::new(QueueState::default())) }, rx)
    }

    pub fn submit(&self, agent_id: &str, prompt: &str) -> Result<bool, String> {
        if prompt.trim().is_empty() {
            return Err("prompt must not be empty".into());
        }
        let agent = {
            let state = self.rt.state.lock().unwrap();
            state.agents.iter().find(|a| a.id == agent_id).cloned()
                .ok_or_else(|| format!("unknown agent {}", agent_id))?
        };
        if agent.status == "blocked" && agent.pending_question.is_some() {
            return self.reply(agent_id, prompt);
        }
        let started = {
            let mut q = self.queue.lock().unwrap();
            if q.active.contains(agent_id) {
                q.pending.entry(agent_id.to_string()).or_default().push_back(prompt.to_string());
                false
            } else {
                q.active.insert(agent_id.to_string());
                true
            }
        };
        if started {
            let rt = Arc::clone(&self.rt);
            let tx = self.tx.clone();
            let queue = Arc::clone(&self.queue);
            let mut next_prompt = prompt.to_string();
            thread::spawn(move || loop {
                let mut sink = ChannelEventSink { agent_id: agent.id.clone(), tx: tx.clone() };
                let _ = run_agent_turn(&rt, &agent, &next_prompt, &mut sink);
                let next = {
                    let mut q = queue.lock().unwrap();
                    let next = q.pending.get_mut(&agent.id).and_then(|d| d.pop_front());
                    if next.is_none() {
                        q.active.remove(&agent.id);
                    }
                    next
                };
                match next {
                    Some(p) => next_prompt = p,
                    None => break,
                }
            });
        }
        Ok(started)
    }

    pub fn reply(&self, agent_id: &str, text: &str) -> Result<bool, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("reply must not be empty".into());
        }
        let mut asks = self.rt.asks.lock().unwrap();
        if !asks.contains_key(agent_id) {
            return Err(format!("agent {} is not waiting for a reply", agent_id));
        }
        {
            let mut state = self.rt.state.lock().unwrap();
            if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
                a.status = "working".into();
                a.pending_question = None;
            }
            let _ = save_state(&self.rt.state_dir, &state);
        }
        asks.insert(agent_id.to_string(), Some(text.to_string()));
        if let Some(tx) = &self.rt.events {
            let _ = tx.send((agent_id.to_string(), EngineEvent::Status("working".into())));
        }
        self.rt.ask_condvar.notify_all();
        Ok(true)
    }

    pub fn is_active(&self, agent_id: &str) -> bool {
        self.queue.lock().unwrap().active.contains(agent_id)
    }

    pub fn queued_counts(&self) -> HashMap<String, usize> {
        self.queue.lock().unwrap().pending.iter()
            .filter_map(|(id, q)| (!q.is_empty()).then_some((id.clone(), q.len())))
            .collect()
    }
}

pub(crate) fn run_agent(rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
    set_status(rt, &ctx.id, "working");
    sink.emit(EngineEvent::Status("working".into()));
    let result = agent_loop(rt, ctx, brief, sink);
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
    let mut history = load_session_history(&rt.state_dir, &ctx.id);
    if history.is_empty() && !config.system_prompt.is_empty() {
        history.push(Message::new("system", Some(config.system_prompt.clone())));
    }
    history.push(Message::new("user", Some(brief.to_string())));

    for _ in 0..config.max_turns {
        let (messages, comp_usage, compacted) = compact_history(config, &history)?;
        if compacted {
            history = messages.clone();
            append_session(rt, &ctx.id, &history);
            if let Some(u) = comp_usage {
                record_usage(rt, &ctx.id, &[], "", Some(u));
            }
        }
        let response = request(config, &messages, sink)?;
        record_usage(rt, &ctx.id, &messages, &response.text, response.usage);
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
        for call in &response.tool_calls {
            sink.emit(EngineEvent::ToolCall { name: call.function.name.clone(), arguments: call.function.arguments.clone() });
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute_tool(&call.function.name, &call.function.arguments, rt, ctx)
            })).unwrap_or_else(|_| format!("error: tool {} panicked", call.function.name));
            sink.emit(EngineEvent::ToolResult { name: call.function.name.clone(), result: result.clone() });
            history.push(Message {
                tool_call_id: Some(call.id.clone()),
                name: Some(call.function.name.clone()),
                ..Message::new("tool", Some(result))
            });
        }
        append_session(rt, &ctx.id, &history);
    }
    Err(format!("max turns exceeded ({})", config.max_turns))
}

fn record_usage(rt: &Arc<Runtime>, agent_id: &str, messages: &[Message], text: &str, usage: Option<Usage>) {
    let prompt = usage.as_ref().and_then(|u| u.prompt_tokens)
        .unwrap_or_else(|| messages.iter().map(message_tokens).sum::<usize>() as u64);
    let completion = usage.as_ref().and_then(|u| u.completion_tokens)
        .unwrap_or_else(|| message_tokens(&Message::new("assistant", Some(text.to_string()))) as u64);
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
        a.prompt_tokens = a.prompt_tokens.saturating_add(prompt);
        a.completion_tokens = a.completion_tokens.saturating_add(completion);
    }
    let _ = save_state(&rt.state_dir, &state);
}

