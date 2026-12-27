use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{mpsc, Condvar, Mutex};
use crate::tools::truncate;

#[derive(Clone, Debug)]
pub struct Config {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub context_cap: usize,
    pub max_turns: usize,
    pub max_retries: usize,
    pub retry_base_ms: u64,
    pub request_timeout_s: u64,
    pub headers: HashMap<String, String>,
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
    pub(crate) fn new(role: &str, content: Option<String>) -> Self {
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
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub pending_question: Option<String>,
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
    pub asks: Mutex<HashMap<String, Option<String>>>,
    pub ask_condvar: Condvar,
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
pub(crate) struct AgentCtx {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) workspace: String,
    pub(crate) cwd: PathBuf,
    pub(crate) depth: usize,
}

pub(crate) struct Usage {
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) completion_tokens: Option<u64>,
}

pub(crate) struct StreamResult {
    pub(crate) text: String,
    pub(crate) tool_calls: Vec<ToolCall>,
    pub(crate) usage: Option<Usage>,
}
