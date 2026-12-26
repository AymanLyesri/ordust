use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub mod config;
pub mod tui;
pub use tui::{tui_main, TuiState};

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_CONTEXT_CAP: usize = 60_000;
pub const DEFAULT_MAX_TURNS: usize = 25;
pub const MAX_CHILDREN: usize = 5;
pub const MAX_DEPTH: usize = 3;

const MAX_BASH_OUTPUT: usize = 16_384;
const MAX_READ_OUTPUT: usize = 32_768;
static NEXT_AGENT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct Config {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub context_cap: usize,
    pub max_turns: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Message {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Message {
    fn new(role: &str, content: Option<String>) -> Self {
        Self { role: role.into(), content, tool_calls: None, tool_call_id: None, name: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: FunctionCall,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub workspace: String,
    pub cwd: String,
    pub status: String,
    pub session_file: String,
    pub created: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct State {
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
}

/// Stderr writer that locks only for each write, so nested child threads never deadlock.
pub struct StderrWriter;
impl Write for StderrWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        std::io::stderr().lock().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stderr().flush()
    }
}

/// Shared mutable agent/workspace state; the config and state dir are immutable.
pub struct Runtime {
    pub state: Mutex<State>,
    pub config: Config,
    pub state_dir: PathBuf,
    /// Optional channel for child agent events (the parent turn receives its own sink).
    pub events: Option<mpsc::Sender<(String, EngineEvent)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    TextDelta(String),
    ToolCall { name: String, arguments: String },
    ToolResult { name: String, result: String },
    Status(String),
    Done(String),
    Error(String),
}

pub trait EventSink {
    fn emit(&mut self, event: EngineEvent);
}

/// Headless sink preserving stdout streaming and tool lines on stderr.
pub struct IoEventSink<'a, W: Write, E: Write> {
    pub out: &'a mut W,
    pub err: &'a mut E,
}

impl<W: Write, E: Write> EventSink for IoEventSink<'_, W, E> {
    fn emit(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::TextDelta(chunk) => {
                let _ = self.out.write_all(chunk.as_bytes());
                let _ = self.out.flush();
            }
            EngineEvent::ToolCall { name, arguments } => {
                let _ = writeln!(self.err, "tool {}: {}", name, truncate(&arguments, 200));
            }
            _ => {}
        }
    }
}

pub struct ChannelEventSink {
    pub agent_id: String,
    pub tx: mpsc::Sender<(String, EngineEvent)>,
}

impl EventSink for ChannelEventSink {
    fn emit(&mut self, event: EngineEvent) {
        let _ = self.tx.send((self.agent_id.clone(), event));
    }
}

#[derive(Clone)]
struct AgentCtx {
    id: String,
    name: String,
    workspace: String,
    cwd: PathBuf,
    depth: usize,
}

struct StreamResult {
    text: String,
    tool_calls: Vec<ToolCall>,
}

pub fn default_state_dir() -> PathBuf {
    std::env::var_os("ORDUST_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join(".local/state/ordust"))
}

pub fn load_state(state_dir: &Path) -> Result<State, String> {
    let path = state_dir.join("state.json");
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| format!("cannot parse {}: {}", path.display(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(format!("cannot read {}: {}", path.display(), e)),
    }
}

/// Reset agents left "working" by a previous process; returns the reconciled state.
pub fn reconcile_stale_status(state_dir: &Path) -> Result<State, String> {
    let mut state = load_state(state_dir)?;
    let mut dirty = false;
    for agent in &mut state.agents {
        if agent.status == "working" {
            agent.status = "idle".into();
            dirty = true;
        }
    }
    if dirty {
        save_state(state_dir, &state)?;
    }
    Ok(state)
}

pub fn save_state(state_dir: &Path, state: &State) -> Result<(), String> {
    fs::create_dir_all(state_dir).map_err(|e| format!("cannot create state dir {}: {}", state_dir.display(), e))?;
    let tmp = state_dir.join(format!("state.json.tmp.{}.{}", std::process::id(), NEXT_AGENT.fetch_add(1, Ordering::Relaxed)));
    fs::write(&tmp, serde_json::to_string_pretty(state).map_err(|e| format!("serialize state: {}", e))?)
        .map_err(|e| format!("write state: {}", e))?;
    fs::rename(&tmp, state_dir.join("state.json")).map_err(|e| format!("rename state: {}", e))
}

pub fn ensure_workspace(state: &mut State, cwd: &Path) -> Workspace {
    let path = cwd.to_string_lossy().into_owned();
    if let Some(ws) = state.workspaces.iter().find(|w| w.path == path) {
        return ws.clone();
    }
    let name = cwd.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
    let ws = Workspace { id: format!("w{}", state.workspaces.len() + 1), name, path };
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

/// One synchronous headless agent loop using the default state dir.
pub fn run_loop<W: Write, E: Write>(
    config: &Config,
    brief: &str,
    out: &mut W,
    err: &mut E,
) -> Result<(), String> {
    run_root(config, brief, "root", &default_state_dir(), out, err)
}

/// Run a root agent, registering its workspace and agent in `state_dir`.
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

/// Create a workspace for `dir` (default cwd) with a root agent named after the directory.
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

/// Best-effort load of the last recorded history snapshot for an agent.
pub fn load_session_history(state_dir: &Path, agent_id: &str) -> Vec<Message> {
    let path = state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
    let Ok(raw) = fs::read_to_string(path) else { return Vec::new() };
    raw.lines().rev()
        .find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
        .unwrap_or_default()
}

/// Run a single turn for a registered agent, feeding events to `sink`.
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

/// Runs agent turns on background threads with a per-agent prompt queue.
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

    /// Deliver `prompt` now if idle, or queue it for the current turn's boundary.
    /// Returns true when a turn was started immediately.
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

fn next_created(state: &State) -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    state.agents.iter().map(|a| a.created).max().unwrap_or(0).max(now).saturating_add(1)
}

fn new_agent(state: &mut State, parent_id: Option<String>, name: &str, workspace: &str, cwd: &Path, state_dir: &Path) -> Agent {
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
    }
}

fn set_status(rt: &Runtime, id: &str, status: &str) {
    let mut state = rt.state.lock().unwrap();
    if let Some(a) = state.agents.iter_mut().find(|a| a.id == id) {
        a.status = status.to_string();
    }
    let _ = save_state(&rt.state_dir, &state);
}

fn append_session(rt: &Runtime, agent_id: &str, history: &[Message]) {
    let path = rt.state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
    let _ = fs::create_dir_all(path.parent().unwrap());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        if let Ok(line) = serde_json::to_string(history) {
            let _ = writeln!(f, "{}", line);
            let _ = f.flush();
        }
    }
}

fn run_agent(rt: &Arc<Runtime>, ctx: &AgentCtx, brief: &str, sink: &mut dyn EventSink) -> Result<String, String> {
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

/// Group assistant tool calls with their tool results so neither can be dropped alone.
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
    let response = ureq::post(&url)
        .set("Authorization", &format!("Bearer {}", config.api_key))
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream")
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

fn resolve_path(path: &str, cwd: &Path) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
}

fn execute_tool(name: &str, arguments: &str, rt: &Arc<Runtime>, ctx: &AgentCtx) -> String {
    let args: Value = match serde_json::from_str(arguments) {
        Ok(v) => v,
        Err(e) => return format!("error: invalid tool arguments: {}", e),
    };
    let field = |k: &str| args[k].as_str();
    let path_of = |k: &str| field(k).map(|p| resolve_path(p, &ctx.cwd));
    match name {
        "bash" => tool_bash(&args, &ctx.cwd),
        "read" => {
            let Some(path) = path_of("path") else { return "error: missing path".into() };
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => return format!("error: {}", e),
            };
            let offset = args["offset"].as_u64().unwrap_or(1) as usize;
            if offset == 0 {
                return "error: offset must be >= 1".into();
            }
            let limit = args["limit"].as_u64().map(|n| n as usize).unwrap_or(usize::MAX);
            let selected: String = content.lines().skip(offset - 1).take(limit).collect::<Vec<_>>().join("\n");
            truncate(&selected, MAX_READ_OUTPUT)
        }
        "write" => {
            let (Some(path), Some(content)) = (path_of("path"), field("content")) else {
                return "error: write requires path and content".into()
            };
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        return format!("error: {}", e);
                    }
                }
            }
            match fs::write(&path, content) {
                Ok(()) => format!("wrote {} bytes to {}", content.len(), path.display()),
                Err(e) => format!("error: {}", e),
            }
        }
        "edit" => {
            let (Some(path), Some(old), Some(new)) = (path_of("path"), field("old"), field("new")) else {
                return "error: edit requires path, old and new".into()
            };
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => return format!("error: {}", e),
            };
            let count = content.matches(old).count();
            if count != 1 {
                return format!("error: expected exactly 1 match for old text, found {}", count);
            }
            match fs::write(&path, content.replacen(old, new, 1)) {
                Ok(()) => format!("edited {}", path.display()),
                Err(e) => format!("error: {}", e),
            }
        }
        "spawn_agent" => tool_spawn_agent(&args, rt, ctx),
        _ => format!("error: unknown tool {}", name),
    }
}

fn tool_spawn_agent(args: &Value, rt: &Arc<Runtime>, ctx: &AgentCtx) -> String {
    let Some(prompt) = args["prompt"].as_str() else { return "error: spawn_agent requires prompt".into() };
    if prompt.trim().is_empty() {
        return "error: prompt must not be empty".into();
    }
    let name = args["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("child").to_string();
    let child_cwd = match args["dir"].as_str() {
        Some(d) if !d.trim().is_empty() => resolve_path(d, &ctx.cwd),
        _ => ctx.cwd.clone(),
    };
    let child = {
        let mut state = rt.state.lock().unwrap();
        let children = state.agents.iter().filter(|a| a.parent_id.as_deref() == Some(&ctx.id)).count();
        if children >= MAX_CHILDREN {
            return format!("error: max children ({}) exceeded for agent {}", MAX_CHILDREN, ctx.name);
        }
        if ctx.depth >= MAX_DEPTH {
            return format!("error: max depth ({}) exceeded", MAX_DEPTH);
        }
        if let Err(e) = fs::create_dir_all(&child_cwd) {
            return format!("error: {}", e);
        }
        let child = new_agent(&mut state, Some(ctx.id.clone()), &name, &ctx.workspace, &child_cwd, &rt.state_dir);
        state.agents.push(child.clone());
        if let Err(e) = save_state(&rt.state_dir, &state) {
            return format!("error: saving state: {}", e);
        }
        child
    };
    let child_ctx = AgentCtx {
        id: child.id, name: child.name, workspace: child.workspace, cwd: child_cwd, depth: ctx.depth + 1,
    };
    let child_name = child_ctx.name.clone();
    let rt2 = Arc::clone(rt);
    let prompt = prompt.to_string();
    let result = thread::spawn(move || {
        let mut captured = Vec::new();
        let mut err = StderrWriter;
        match rt2.events.clone() {
            Some(tx) => {
                let mut sink = ChannelEventSink { agent_id: child_ctx.id.clone(), tx };
                run_agent(&rt2, &child_ctx, &prompt, &mut sink)
            }
            None => {
                let mut sink = IoEventSink { out: &mut captured, err: &mut err };
                run_agent(&rt2, &child_ctx, &prompt, &mut sink)
            }
        }
    }).join();
    match result {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => format!("error: child agent {} failed: {}", child_name, e),
        Err(_) => format!("error: child agent {} panicked", child_name),
    }
}

fn tool_bash(args: &Value, cwd: &Path) -> String {
    let Some(command) = args["command"].as_str() else { return "error: missing command".into() };
    let timeout_s = args["timeout_s"].as_f64().unwrap_or(60.0).clamp(0.1, 600.0);
    let mut child = match Command::new("sh").arg("-c").arg(command).current_dir(cwd)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return format!("error: {}", e),
    };
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx_o, rx_o) = mpsc::channel();
    let (tx_e, rx_e) = mpsc::channel();
    thread::spawn(move || { let mut b = Vec::new(); let _ = stdout.read_to_end(&mut b); let _ = tx_o.send(b); });
    thread::spawn(move || { let mut b = Vec::new(); let _ = stderr.read_to_end(&mut b); let _ = tx_e.send(b); });
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_s);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap_or(None) {
            break Some(st);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let mut output = String::from_utf8_lossy(&rx_o.recv().unwrap_or_default()).into_owned();
    output.push_str(&String::from_utf8_lossy(&rx_e.recv().unwrap_or_default()));
    let header = match status {
        Some(st) => format!("exit code: {}", st.code().unwrap_or(-1)),
        None => format!("timed out after {}s", timeout_s),
    };
    format!("{}\n{}", header, truncate(&output, MAX_BASH_OUTPUT))
}

fn truncate(s: &str, max: usize) -> String {
    let len = s.chars().count();
    if len <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max * 3 / 4).collect();
    let tail: String = s.chars().skip(len - max / 4).collect();
    format!("{}\n... [truncated] ...\n{}", head, tail)
}
