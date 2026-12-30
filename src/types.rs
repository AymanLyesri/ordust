use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Instant;
use crate::config::credential::Credential;
use crate::pricing::Pricing;
use crate::tools::truncate;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    #[default]
    Yolo,
    Auto,
    Strict,
}

impl PermissionMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "yolo" => Ok(Self::Yolo),
            "auto" => Ok(Self::Auto),
            "strict" => Ok(Self::Strict),
            _ => Err("expected yolo, auto or strict".into()),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Yolo => "yolo",
            Self::Auto => "auto",
            Self::Strict => "strict",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PendingApproval {
    pub tool: String,
    pub summary: String,
}

#[derive(Clone, Debug)]
pub enum Wait {
    Question,
    Approval(PendingApproval),
}

#[derive(Clone, Debug)]
pub enum WaitReply {
    Question(String),
    Approval(bool),
}

#[derive(Clone, Debug)]
pub struct FallbackModel {
    pub provider: Option<String>,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub headers: HashMap<String, String>,
    pub credential: Arc<Mutex<Option<Credential>>>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub permission_mode: PermissionMode,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub provider: Option<String>,
    pub tool_output_cap: usize,
    pub max_session_tokens: u64,
    pub system_prompt: String,
    pub context_cap: usize,
    pub context_cap_explicit: bool,
    pub max_turns: usize,
    pub max_retries: usize,
    pub retry_base_ms: u64,
    pub request_timeout_s: u64,
    pub headers: HashMap<String, String>,
    pub credential: Arc<Mutex<Option<Credential>>>,
    pub worktree_root: PathBuf,
    pub editor_cmd: Option<String>,
    pub notifications: bool,
    pub pricing: HashMap<String, Pricing>,
    pub fallback_models: Vec<FallbackModel>,
    pub max_cost_usd: Option<f64>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
}

impl Message {
    pub(crate) fn new(role: &str, content: Option<String>) -> Self {
        Self { role: role.into(), content, tool_calls: None, tool_call_id: None, name: None, reasoning: None, images: None }
    }

    pub fn for_provider(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Some(obj) = value.as_object_mut() {
            obj.remove("reasoning");
            obj.remove("images");
            if let Some(paths) = self.images.as_ref() {
                let mut parts = Vec::new();
                if let Some(text) = self.content.as_deref() {
                    parts.push(serde_json::json!({"type": "text", "text": text}));
                }
                for path in paths {
                    if let Some(part) = crate::image::image_part(path) {
                        parts.push(part);
                    }
                }
                if !parts.is_empty() {
                    obj.insert("content".into(), Value::Array(parts));
                }
            }
        }
        value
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
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub pending_question: Option<String>,
    #[serde(default)]
    pub pending_options: Vec<String>,
    #[serde(default)]
    pub pending_approval: Option<PendingApproval>,
    #[serde(default)]
    pub token_ratio: f32,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub last_tok_s: f32,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub reported_cost: f64,
    #[serde(default = "default_profile")]
    pub profile: String,
    #[serde(default)]
    pub parent_notified: bool,
    #[serde(default)]
    pub generation: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<String>,
}

impl Default for Agent {
    fn default() -> Self {
        Self {
            id: String::new(), name: String::new(), parent_id: None, workspace: String::new(),
            cwd: String::new(), status: "idle".into(), session_file: String::new(), created: 0,
            prompt_tokens: 0, completion_tokens: 0, pending_question: None, pending_options: Vec::new(),
            pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0,
            cached_tokens: 0, reported_cost: 0.0, profile: default_profile(),
            parent_notified: false, generation: 0, pid: None, queue: Vec::new(),
        }
    }
}

pub fn default_profile() -> String {
    crate::profiles::DEFAULT_PROFILE.to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub file: String,
    pub name: String,
    pub messages: usize,
    pub preview: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub system_prompt: Option<String>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self { id: String::new(), name: String::new(), path: String::new(), system_prompt: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UiPrefs {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub font_size: Option<f32>,
    #[serde(default)]
    pub sidebar_width: Option<f32>,
    #[serde(default)]
    pub collapsed: Vec<String>,
    #[serde(default)]
    pub selected_agent: Option<String>,
    #[serde(default)]
    pub sidebar_scroll: f32,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            font_size: None,
            sidebar_width: None,
            collapsed: Vec::new(),
            selected_agent: None,
            sidebar_scroll: 0.0,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct State {
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub ui: UiPrefs,
    #[serde(default)]
    pub generations: std::collections::BTreeMap<String, u64>,
}

pub struct StderrWriter;
impl Write for StderrWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        std::io::stderr().lock().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stderr().flush()
    }
}

pub struct Runtime {
    pub state: Mutex<State>,
    pub config: Config,
    pub state_dir: PathBuf,
    pub events: Option<mpsc::Sender<(String, EngineEvent)>>,
    pub asks: Mutex<HashMap<String, (Wait, Option<WaitReply>)>>,
    pub ask_condvar: Condvar,
    pub cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub active: Mutex<HashSet<String>>,
    pub active_condvar: Condvar,
    pub owned_agents: Mutex<HashSet<String>>,
}

impl Runtime {
    pub(crate) fn own_agent(&self, id: &str) {
        self.owned_agents.lock().unwrap().insert(id.to_string());
    }

    pub(crate) fn save_state(&self) -> Result<(), String> {
        let owned = self.owned_agents.lock().unwrap();
        if owned.is_empty() {
            let state = self.state.lock().unwrap();
            return crate::save_state(&self.state_dir, &state);
        }
        let state = self.state.lock().unwrap();
        crate::state::save_merged_state(&self.state_dir, &state, &owned)
    }

    pub fn cancel_token(&self, agent_id: &str) -> Arc<AtomicBool> {
        self.cancels.lock().unwrap()
            .entry(agent_id.to_string())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)))
            .clone()
    }

    pub(crate) fn is_active(&self, agent_id: &str) -> bool {
        self.active.lock().unwrap().contains(agent_id)
    }

    pub(crate) fn wait_inactive(&self, ids: &[String], deadline: Instant) -> bool {
        let mut active = self.active.lock().unwrap();
        loop {
            if !ids.iter().any(|id| active.contains(id)) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, result) = self.active_condvar.wait_timeout(active, deadline - now).unwrap();
            active = guard;
            if result.timed_out() {
                return !ids.iter().any(|id| active.contains(id));
            }
        }
    }
}

pub(crate) fn check_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        Err(crate::CANCELLED.into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Sending,
    Sent,
    Thinking,
    Replying,
    Executing,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineEvent {
    UserPrompt(String),
    TextDelta(String),
    ToolCall { name: String, arguments: String },
    ToolOutput { name: String, chunk: String },
    ToolResult { name: String, result: String },
    ThinkingDelta(String),
    Phase(Phase),
    Status(String),
    Notice(String),
    Done(String),
    Error(String),
}

pub trait EventSink {
    fn emit(&mut self, event: EngineEvent);
}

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
            EngineEvent::Notice(text) => {
                let _ = writeln!(self.err, "{}", text);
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
pub(crate) struct AgentCtx {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) profile: String,
    pub(crate) workspace: String,
    pub(crate) cwd: PathBuf,
    pub(crate) depth: usize,
}

pub struct Usage {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub reported_cost: Option<f64>,
}

pub(crate) struct StreamResult {
    pub(crate) text: String,
    pub(crate) reasoning: String,
    pub(crate) tool_calls: Vec<ToolCall>,
    pub(crate) usage: Option<Usage>,
}
