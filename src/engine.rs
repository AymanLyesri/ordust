use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use crate::default_state_dir;
use crate::state::{append_session, ensure_workspace, new_agent, reconcile_stale_status, save_state, set_status};
use crate::tools::execute_tool;
use crate::types::{Agent, AgentCtx, ChannelEventSink, Config, EngineEvent, EventSink, FunctionCall, IoEventSink, Message, Runtime, State, StreamResult, ToolCall};
use crate::{MAX_DEPTH};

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
    let runtime = Arc::new(Runtime { state: Mutex::new(state), config: config.clone(), state_dir: state_dir.to_path_buf(), events: None });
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
        let rt = Arc::new(Runtime { state: Mutex::new(state), config, state_dir, events: Some(tx.clone()) });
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
        let messages = trim_history(&history, config.context_cap);
        let response = request(config, &messages, sink)?;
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
            let result = execute_tool(&call.function.name, &call.function.arguments, rt, ctx);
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

fn message_tokens(m: &Message) -> usize {
    let mut chars = m.content.as_deref().unwrap_or("").len()
        + m.tool_call_id.as_deref().unwrap_or("").len()
        + m.name.as_deref().unwrap_or("").len();
    if let Some(calls) = &m.tool_calls {
        for c in calls {
            chars += c.id.len() + c.function.name.len() + c.function.arguments.len();
        }
    }
    (chars + 3) / 4 + 1
}

fn trim_history(history: &[Message], cap: usize) -> Vec<Message> {
    let system: Vec<Message> = history.iter().take_while(|m| m.role == "system").cloned().collect();
    let mut groups: Vec<Vec<Message>> = Vec::new();
    let mut i = system.len();
    while i < history.len() {
        let mut group = vec![history[i].clone()];
        if history[i].tool_calls.as_ref().is_some_and(|c| !c.is_empty()) {
            i += 1;
            while i < history.len() && history[i].role == "tool" {
                group.push(history[i].clone());
                i += 1;
            }
        } else {
            i += 1;
        }
        groups.push(group);
    }
    let total = |groups: &[Vec<Message>]| -> usize {
        system.iter().chain(groups.iter().flatten()).map(message_tokens).sum()
    };
    while total(&groups) > cap && groups.len() > 1 {
        groups.remove(0);
    }
    system.into_iter().chain(groups.into_iter().flatten()).collect()
}

fn tool_schemas() -> Value {
    json!([
        {"type": "function", "function": {
            "name": "bash", "description": "Run a shell command in the current directory.",
            "parameters": {"type": "object", "properties": {
                "command": {"type": "string"}, "timeout_s": {"type": "number"}
            }, "required": ["command"]}
        }},
        {"type": "function", "function": {
            "name": "read", "description": "Read a file, optionally starting at line offset (1-based) and taking limit lines.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}
            }, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "write", "description": "Write content to a file, creating parent directories.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "content": {"type": "string"}
            }, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "edit", "description": "Replace exact old text with new text in a file; old must occur exactly once.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}
            }, "required": ["path", "old", "new"]}
        }},
        {"type": "function", "function": {
            "name": "spawn_agent", "description": "Spawn a child agent that runs its own loop and returns its final answer.",
            "parameters": {"type": "object", "properties": {
                "prompt": {"type": "string"}, "name": {"type": "string"}, "dir": {"type": "string"}
            }, "required": ["prompt"]}
        }}
    ])
}

fn request(config: &Config, messages: &[Message], sink: &mut dyn EventSink) -> Result<StreamResult, String> {
    let url = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));
    let body = json!({
        "model": config.model,
        "stream": true,
        "messages": messages,
        "tools": tool_schemas()
    });
    let mut req = ureq::post(&url)
        .set("Authorization", &format!("Bearer {}", config.api_key))
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream");
    for (k, v) in &config.headers {
        req = req.set(k.as_str(), v.as_str());
    }
    let response = req
        .timeout(Duration::from_secs(600))
        .send_string(&serde_json::to_string(&body).map_err(|e| format!("serialize request: {}", e))?)
        .map_err(|e| match e {
            ureq::Error::Status(code, r) => {
                let mut s = String::new();
                let _ = r.into_reader().take(4096).read_to_string(&mut s);
                format!("HTTP {}: {}", code, s.trim())
            }
            ureq::Error::Transport(t) => format!("request failed: {}", t),
        })?;
    parse_sse(response.into_reader(), sink)
}

fn parse_sse<R: Read>(reader: R, sink: &mut dyn EventSink) -> Result<StreamResult, String> {
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    let mut text = String::new();
    let mut calls: Vec<Option<ToolCall>> = Vec::new();
    let mut saw_done = false;
    let mut finish: Option<String> = None;

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("stream read failed: {}", e)),
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let Some(data) = trimmed.strip_prefix("data:") else { continue };
        let data = data.trim_start();
        if data == "[DONE]" {
            saw_done = true;
            break;
        }
        let value: Value = serde_json::from_str(data).map_err(|e| format!("invalid SSE JSON: {}", e))?;
        let Some(choice) = value["choices"].as_array().and_then(|a| a.first()) else { continue };
        if let Some(fr) = choice["finish_reason"].as_str() {
            finish = Some(fr.to_string());
        }
        let delta = &choice["delta"];
        if let Some(chunk) = delta["content"].as_str() {
            text.push_str(chunk);
            sink.emit(EngineEvent::TextDelta(chunk.to_string()));
        }
        if let Some(tcs) = delta["tool_calls"].as_array() {
            for tc in tcs {
                let idx = tc["index"].as_u64().unwrap_or(0) as usize;
                while calls.len() <= idx {
                    calls.push(None);
                }
                let slot = calls[idx].get_or_insert_with(|| ToolCall {
                    id: String::new(),
                    kind: "function".into(),
                    function: FunctionCall { name: String::new(), arguments: String::new() },
                });
                if let Some(id) = tc["id"].as_str() {
                    if !id.is_empty() {
                        slot.id = id.to_string();
                    }
                }
                if let Some(name) = tc["function"]["name"].as_str() {
                    slot.function.name.push_str(name);
                }
                if let Some(args) = tc["function"]["arguments"].as_str() {
                    slot.function.arguments.push_str(args);
                }
            }
        }
    }
    if !saw_done {
        return Err("truncated SSE: stream ended before [DONE]".into());
    }
    match finish.as_deref() {
        Some("stop") | Some("tool_calls") => Ok(StreamResult { text, tool_calls: calls.into_iter().flatten().collect() }),
        Some("length") => Err("truncated SSE: finish_reason=length".into()),
        Some(other) => Err(format!("request stopped: finish_reason={}", other)),
        None => Err("truncated SSE: missing finish_reason".into()),
    }
}
