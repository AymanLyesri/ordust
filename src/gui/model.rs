pub use crate::{load_session_history, Agent, EngineEvent, Message, State, Workspace};
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

pub const HELP: &str = "Tab focus | Up/Down or j/k | PgUp/PgDn | wheel | w new workspace | Enter | Esc | Ctrl-C";

pub const SIDEBAR_WIDTH: f32 = 280.0;
pub const HEADER_HEIGHT: f32 = 36.0;
pub const ROW_HEIGHT: f32 = 26.0;
pub const INPUT_HEIGHT: f32 = 40.0;
pub const FOOTER_HEIGHT: f32 = 24.0;

#[derive(Clone, Debug)]
pub enum TreeRow {
    Workspace(Workspace),
    Agent { agent: Agent, depth: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    User,
    Assistant,
    ToolCall,
    ToolResult,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptLine {
    pub kind: TranscriptKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Input,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
    SidebarRow(usize),
    NewWorkspaceButton,
    Input,
    Content,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutGeometry {
    pub sidebar_width: f32,
    pub header_height: f32,
    pub row_height: f32,
    pub row_count: usize,
    pub input_top: f32,
    pub footer_top: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputAction {
    Submit { agent_id: String, prompt: String },
    NewWorkspace { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Quit,
    Redraw,
    Submit { agent_id: String, prompt: String },
    NewWorkspace { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

pub fn status_glyph(status: &str) -> &'static str {
    match status {
        "working" => "⟳",
        "done" => "✓",
        "error" => "✗",
        "idle" => "○",
        _ => "·",
    }
}

pub fn format_tree_row(row: &TreeRow, queued: usize) -> String {
    match row {
        TreeRow::Workspace(ws) => format!("▸ {} ({})", ws.name, ws.path),
        TreeRow::Agent { agent, depth } => {
            let suffix = if queued > 0 { format!("  {} queued", queued) } else { String::new() };
            format!("{}{} {}{}", "  ".repeat(depth + 1), status_glyph(&agent.status), agent.name, suffix)
        }
    }
}

pub fn tree_rows(state: &State) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for ws in &state.workspaces {
        rows.push(TreeRow::Workspace(ws.clone()));
        let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate()
            .filter(|(_, a)| a.workspace == ws.id)
            .collect();
        indexed.sort_by_key(|(i, a)| (a.created, *i));
        fn visit(parent: Option<&str>, depth: usize, agents: &[(usize, &Agent)], rows: &mut Vec<TreeRow>) {
            for (_, a) in agents.iter().filter(|(_, a)| a.parent_id.as_deref() == parent) {
                rows.push(TreeRow::Agent { agent: (*a).clone(), depth });
                visit(Some(&a.id), depth + 1, agents, rows);
            }
        }
        visit(None, 0, &indexed, &mut rows);
    }
    rows
}

pub fn messages_to_lines(messages: &[Message]) -> Vec<TranscriptLine> {
    let mut lines = Vec::new();
    for m in messages {
        match m.role.as_str() {
            "system" => {}
            "tool" => lines.push(TranscriptLine {
                kind: TranscriptKind::ToolResult,
                text: format!("{} {}", m.name.as_deref().unwrap_or("tool"), shorten(m.content.as_deref().unwrap_or(""), 400)),
            }),
            role => {
                if let Some(text) = m.content.as_deref().filter(|s| !s.is_empty()) {
                    lines.push(TranscriptLine {
                        kind: if role == "user" { TranscriptKind::User } else { TranscriptKind::Assistant },
                        text: text.to_string(),
                    });
                }
                if let Some(calls) = &m.tool_calls {
                    for c in calls {
                        lines.push(TranscriptLine {
                            kind: TranscriptKind::ToolCall,
                            text: format!("{} {}", c.function.name, shorten(&c.function.arguments, 200)),
                        });
                    }
                }
            }
        }
    }
    lines
}

pub fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head: String = chars[..max].iter().collect();
    format!("{}…", head)
}

pub fn hit_test(x: f32, y: f32, g: &LayoutGeometry) -> ClickTarget {
    if x < g.sidebar_width {
        if y < g.header_height {
            return ClickTarget::NewWorkspaceButton;
        }
        let idx = ((y - g.header_height) / g.row_height).floor() as isize;
        if idx >= 0 && (idx as usize) < g.row_count {
            return ClickTarget::SidebarRow(idx as usize);
        }
        return ClickTarget::None;
    }
    if y >= g.input_top && y < g.footer_top {
        ClickTarget::Input
    } else {
        ClickTarget::Content
    }
}

pub struct GuiState {
    pub state: State,
    pub transcripts: HashMap<String, Vec<TranscriptLine>>,
    pub rows: Vec<TreeRow>,
    pub selected: usize,
    pub focus: Focus,
    pub input: String,
    pub prompt_dir: Option<String>,
    pub scroll: usize,
    pub status_line: String,
    pub queued: HashMap<String, usize>,
    pub model: String,
    state_dir: PathBuf,
}

impl GuiState {
    pub fn with_model(state: State, state_dir: &Path, model: &str) -> Self {
        let mut transcripts = HashMap::new();
        for agent in &state.agents {
            transcripts.insert(agent.id.clone(), messages_to_lines(&load_session_history(state_dir, &agent.id)));
        }
        let rows = tree_rows(&state);
        let selected = rows.iter().position(|r| matches!(r, TreeRow::Agent { .. })).unwrap_or(0);
        Self {
            state,
            transcripts,
            rows,
            selected,
            focus: Focus::Sidebar,
            input: String::new(),
            prompt_dir: None,
            scroll: 0,
            status_line: String::new(),
            queued: HashMap::new(),
            model: model.to_string(),
            state_dir: state_dir.to_path_buf(),
        }
    }

    pub fn sync_queued(&mut self, counts: HashMap<String, usize>) {
        self.queued = counts;
    }

    pub fn refresh_state(&mut self, state: State) {
        let keep = self.selected_agent().map(|a| a.id.clone());
        self.state = state;
        self.rows = tree_rows(&self.state);
        if let Some(id) = keep {
            self.select_agent(&id);
        } else {
            self.selected = self.rows.iter().position(|r| matches!(r, TreeRow::Agent { .. })).unwrap_or(0);
        }
        for agent in &self.state.agents {
            self.transcripts.entry(agent.id.clone())
                .or_insert_with(|| messages_to_lines(&load_session_history(&self.state_dir, &agent.id)));
        }
    }

    pub fn select_agent(&mut self, agent_id: &str) {
        if let Some(i) = self.rows.iter().position(|r| match r {
            TreeRow::Agent { agent, .. } => agent.id == agent_id,
            _ => false,
        }) {
            self.selected = i;
            self.scroll = 0;
        }
    }

    pub fn selected_agent(&self) -> Option<&Agent> {
        match self.rows.get(self.selected) {
            Some(TreeRow::Agent { agent, .. }) => Some(agent),
            _ => None,
        }
    }

    pub fn in_input(&self) -> bool {
        self.focus == Focus::Input
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let next = (self.selected as isize).saturating_add(delta).clamp(0, self.rows.len() as isize - 1);
        self.selected = next as usize;
        self.scroll = 0;
    }

    pub fn scroll_transcript(&mut self, delta: isize) {
        let max = self.transcript_lines().len();
        self.scroll = (self.scroll as isize).saturating_add(delta).clamp(0, max.max(0) as isize) as usize;
    }

    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Focus::Sidebar => Focus::Input,
            Focus::Input => Focus::Sidebar,
        };
    }

    pub fn start_new_workspace(&mut self, default_dir: &Path) {
        self.prompt_dir = Some(default_dir.display().to_string());
        self.input = default_dir.display().to_string();
        self.focus = Focus::Input;
        self.status_line = "new workspace: enter directory path".into();
    }

    pub fn cancel_input(&mut self) {
        if self.prompt_dir.take().is_some() {
            self.input.clear();
            self.status_line.clear();
        }
        self.focus = Focus::Sidebar;
    }

    pub fn set_input(&mut self, text: String) {
        self.input = text;
    }

    pub fn handle_input_enter(&mut self) -> Option<InputAction> {
        if self.prompt_dir.take().is_some() {
            let raw = self.input.trim();
            let path = if raw.is_empty() {
                env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            } else {
                PathBuf::from(raw)
            };
            self.input.clear();
            self.focus = Focus::Sidebar;
            return Some(InputAction::NewWorkspace { path });
        }
        let prompt = self.input.trim().to_string();
        if prompt.is_empty() {
            return None;
        }
        self.input.clear();
        self.selected_agent().map(|a| InputAction::Submit { agent_id: a.id.clone(), prompt })
    }

    pub fn apply_event(&mut self, agent_id: &str, event: &EngineEvent) {
        let lines = self.transcripts.entry(agent_id.to_string()).or_default();
        match event {
            EngineEvent::TextDelta(chunk) => {
                if lines.last().is_some_and(|l| l.kind == TranscriptKind::Assistant) {
                    lines.last_mut().unwrap().text.push_str(chunk);
                } else {
                    lines.push(TranscriptLine { kind: TranscriptKind::Assistant, text: chunk.clone() });
                }
            }
            EngineEvent::ToolCall { name, arguments } => {
                lines.push(TranscriptLine { kind: TranscriptKind::ToolCall, text: format!("{} {}", name, shorten(arguments, 200)) });
            }
            EngineEvent::ToolResult { name, result } => {
                lines.push(TranscriptLine { kind: TranscriptKind::ToolResult, text: format!("{} {}", name, shorten(result, 400)) });
            }
            EngineEvent::Status(status) => {
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: {}", name, status);
            }
            EngineEvent::Done(text) => {
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: done {}", name, shorten(text, 80));
            }
            EngineEvent::Error(err) => {
                lines.push(TranscriptLine { kind: TranscriptKind::Error, text: err.clone() });
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: error {}", name, shorten(err, 80));
            }
        }
    }

    pub fn transcript_lines(&self) -> Vec<TranscriptLine> {
        let agent_id = match self.selected_agent() {
            Some(a) => a.id.as_str(),
            None => return Vec::new(),
        };
        self.transcripts.get(agent_id).cloned().unwrap_or_default()
    }

    pub fn click_target(&mut self, target: ClickTarget) -> Action {
        match target {
            ClickTarget::SidebarRow(index) => {
                if let Some(row) = self.rows.get(index).cloned() {
                    match row {
                        TreeRow::Workspace(ws) => {
                            if let Some(i) = self.rows.iter().position(|r| matches!(r,
                                TreeRow::Agent { agent, .. } if agent.workspace == ws.id)) {
                                self.selected = i;
                            } else {
                                self.selected = index;
                            }
                        }
                        TreeRow::Agent { .. } => self.selected = index,
                    }
                    self.scroll = 0;
                    self.focus = Focus::Sidebar;
                    return Action::Redraw;
                }
                Action::None
            }
            ClickTarget::NewWorkspaceButton => {
                let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                self.start_new_workspace(&cwd);
                Action::Redraw
            }
            ClickTarget::Input => {
                self.focus = Focus::Input;
                Action::Redraw
            }
            ClickTarget::Content => {
                self.focus = Focus::Sidebar;
                Action::Redraw
            }
            ClickTarget::None => Action::None,
        }
    }

    pub fn handle_key(&mut self, input: KeyInput) -> Action {
        let KeyInput { key, control, alt, .. } = input;
        if control && (key == "c" || key == "d") {
            return Action::Quit;
        }
        match key.as_str() {
            "tab" => {
                self.toggle_focus();
                return Action::Redraw;
            }
            "pageup" => {
                self.scroll_transcript(-5);
                return Action::Redraw;
            }
            "pagedown" => {
                self.scroll_transcript(5);
                return Action::Redraw;
            }
            "escape" => {
                self.cancel_input();
                return Action::Redraw;
            }
            "enter" => {
                return match self.handle_input_enter() {
                    Some(InputAction::Submit { agent_id, prompt }) => Action::Submit { agent_id, prompt },
                    Some(InputAction::NewWorkspace { path }) => Action::NewWorkspace { path },
                    None => Action::Redraw,
                };
            }
            _ => {}
        }
        if self.focus == Focus::Sidebar && !control && !alt {
            match key.as_str() {
                "up" | "k" => {
                    self.move_selection(-1);
                    Action::Redraw
                }
                "down" | "j" => {
                    self.move_selection(1);
                    Action::Redraw
                }
                "q" => Action::Quit,
                "w" => {
                    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                    self.start_new_workspace(&cwd);
                    Action::Redraw
                }
                _ => Action::None,
            }
        } else if self.focus == Focus::Input && !control && !alt {
            match key.as_str() {
                "backspace" => {
                    self.input.pop();
                    Action::Redraw
                }
                _ if key.chars().count() == 1 => {
                    self.input.push_str(&key);
                    Action::Redraw
                }
                _ => Action::None,
            }
        } else {
            Action::None
        }
    }
}
