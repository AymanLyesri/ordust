mod tree;
mod transcript;

pub use tree::{format_tree_row, git_branch, hit_test, needs_attention, status_glyph, tree_detail_line, tree_rows, TreeRow, MAX_TREE_TEXT};
pub use transcript::{compact_path, context_tokens, messages_to_lines, shorten, status_bar_text, TranscriptKind, TranscriptLine};
pub use crate::{load_session_history, Agent, EngineEvent, Message, State, Workspace};

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};

pub const HELP: &str = "Tab focus | ←/→ collapse | Up/Down j/k | PgUp/PgDn | wheel | w new | Enter | Esc | Ctrl-C";

pub const SIDEBAR_WIDTH: f32 = 300.0;
pub const HEADER_HEIGHT: f32 = 44.0;
pub const ROW_HEIGHT: f32 = 30.0;
pub const AGENT_ROW_HEIGHT: f32 = 42.0;
pub const ARROW_WIDTH: f32 = 26.0;
pub const CARD_HEADER_HEIGHT: f32 = 40.0;
pub const CARD_MARGIN: f32 = 10.0;
pub const INPUT_HEIGHT: f32 = 56.0;
pub const STATUS_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Input,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
    SidebarRow(usize),
    ToggleCollapse(usize),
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
    pub arrow_width: f32,
    pub row_count: usize,
    pub input_top: f32,
    pub footer_top: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputAction {
    Submit { agent_id: String, prompt: String },
    Reply { agent_id: String, text: String },
    NewWorkspace { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Quit,
    Redraw,
    Submit { agent_id: String, prompt: String },
    Reply { agent_id: String, text: String },
    NewWorkspace { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

pub struct GuiState {
    pub state: State,
    pub transcripts: HashMap<String, Vec<TranscriptLine>>,
    pub history_tokens: HashMap<String, usize>,
    pub rows: Vec<TreeRow>,
    pub collapsed: HashSet<String>,
    pub selected: usize,
    pub focus: Focus,
    pub input: String,
    pub prompt_dir: Option<String>,
    pub scroll: usize,
    pub auto_follow: bool,
    pub status_line: String,
    pub queued: HashMap<String, usize>,
    pub model: String,
    pub context_cap: usize,
    state_dir: PathBuf,
}

impl GuiState {
    pub fn with_model(state: State, state_dir: &Path, model: &str, context_cap: usize) -> Self {
        let mut transcripts = HashMap::new();
        let mut history_tokens = HashMap::new();
        for agent in &state.agents {
            let history = load_session_history(state_dir, &agent.id);
            history_tokens.insert(agent.id.clone(), context_tokens(&history));
            transcripts.insert(agent.id.clone(), messages_to_lines(&history));
        }
        let collapsed = HashSet::new();
        let rows = tree_rows(&state, &collapsed);
        let selected = rows.iter().position(|r| matches!(r, TreeRow::Agent { .. })).unwrap_or(0);
        Self {
            state,
            transcripts,
            history_tokens,
            rows,
            collapsed,
            selected,
            focus: Focus::Sidebar,
            input: String::new(),
            prompt_dir: None,
            scroll: 0,
            auto_follow: true,
            status_line: String::new(),
            queued: HashMap::new(),
            model: model.to_string(),
            context_cap,
            state_dir: state_dir.to_path_buf(),
        }
    }

    pub fn sync_queued(&mut self, counts: HashMap<String, usize>) {
        self.queued = counts;
    }

    pub fn rebuild_rows(&mut self) {
        let keep = self.selected_agent().map(|a| a.id.clone());
        let keep_ws = self.rows.get(self.selected).and_then(|r| match r {
            TreeRow::Workspace { workspace, .. } => Some(workspace.id.clone()),
            TreeRow::Agent { agent, .. } => Some(agent.workspace.clone()),
            TreeRow::Gap => None,
        });
        self.rows = tree_rows(&self.state, &self.collapsed);
        if let Some(id) = keep {
            if !self.select_agent(&id) {
                if let Some(ws) = keep_ws {
                    self.selected = self.rows.iter().position(|r| matches!(r,
                        TreeRow::Workspace { workspace, .. } if workspace.id == ws)).unwrap_or(0);
                }
            }
        } else if let Some(ws) = keep_ws {
            self.selected = self.rows.iter().position(|r| matches!(r,
                TreeRow::Workspace { workspace, .. } if workspace.id == ws)).unwrap_or(0);
        }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.follow_output();
    }

    pub fn refresh_state(&mut self, state: State) {
        self.state = state;
        for agent in &self.state.agents {
            if !self.transcripts.contains_key(&agent.id) {
                let history = load_session_history(&self.state_dir, &agent.id);
                self.history_tokens.insert(agent.id.clone(), context_tokens(&history));
                self.transcripts.insert(agent.id.clone(), messages_to_lines(&history));
            }
        }
        self.rebuild_rows();
    }

    pub fn toggle_collapse(&mut self, workspace_id: &str) {
        if !self.collapsed.remove(workspace_id) {
            self.collapsed.insert(workspace_id.to_string());
        }
        self.rebuild_rows();
    }

    pub fn collapse_workspace(&mut self, workspace_id: &str) {
        self.collapsed.insert(workspace_id.to_string());
        self.rebuild_rows();
    }

    pub fn expand_workspace(&mut self, workspace_id: &str) {
        self.collapsed.remove(workspace_id);
        self.rebuild_rows();
    }

    pub fn selected_workspace(&self) -> Option<String> {
        match self.rows.get(self.selected) {
            Some(TreeRow::Workspace { workspace, .. }) => Some(workspace.id.clone()),
            Some(TreeRow::Agent { agent, .. }) => Some(agent.workspace.clone()),
            _ => None,
        }
    }

    pub fn select_agent(&mut self, agent_id: &str) -> bool {
        let found = self.rows.iter().position(|r| match r {
            TreeRow::Agent { agent, .. } => agent.id == agent_id,
            _ => false,
        });
        if let Some(i) = found {
            self.selected = i;
            self.follow_output();
        }
        found.is_some()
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
        let mut next = (self.selected as isize).saturating_add(delta).clamp(0, self.rows.len() as isize - 1);
        while matches!(self.rows.get(next as usize), Some(TreeRow::Gap)) {
            let step = if delta < 0 { -1 } else { 1 };
            let candidate = next + step;
            if candidate < 0 || candidate >= self.rows.len() as isize {
                break;
            }
            next = candidate;
        }
        self.selected = next as usize;
        self.follow_output();
    }

    pub fn follow_output(&mut self) {
        self.scroll = self.transcript_lines().len();
        self.auto_follow = true;
    }

    pub fn scroll_transcript(&mut self, delta: isize) {
        let max = self.transcript_lines().len();
        let next = (self.scroll as isize).saturating_add(delta).clamp(0, max as isize) as usize;
        self.scroll = next;
        self.auto_follow = next == max;
    }

    pub fn context_usage(&self) -> (usize, usize) {
        let tokens = self.selected_agent()
            .and_then(|a| self.history_tokens.get(&a.id).copied())
            .unwrap_or(0);
        (tokens, self.context_cap)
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
        self.selected_agent().map(|a| {
            if a.status == "blocked" {
                InputAction::Reply { agent_id: a.id.clone(), text: prompt }
            } else {
                InputAction::Submit { agent_id: a.id.clone(), prompt }
            }
        })
    }

    pub fn apply_event(&mut self, agent_id: &str, event: &EngineEvent) {
        let lines = self.transcripts.entry(agent_id.to_string()).or_default();
        let mut added = 0usize;
        match event {
            EngineEvent::TextDelta(chunk) => {
                added += (chunk.len() + 3) / 4 + 1;
                if lines.last().is_some_and(|l| l.kind == TranscriptKind::Assistant) {
                    lines.last_mut().unwrap().text.push_str(chunk);
                } else {
                    lines.push(TranscriptLine { kind: TranscriptKind::Assistant, text: chunk.clone() });
                }
            }
            EngineEvent::ToolCall { name, arguments } => {
                added += (name.len() + arguments.len() + 3) / 4 + 1;
                lines.push(TranscriptLine { kind: TranscriptKind::ToolCall, text: format!("{} {}", name, shorten(arguments, 200)) });
            }
            EngineEvent::ToolResult { name, result } => {
                added += (name.len() + result.len() + 3) / 4 + 1;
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
        let total = self.history_tokens.get(agent_id).copied().unwrap_or(0) + added;
        self.history_tokens.insert(agent_id.to_string(), total);
        if self.auto_follow {
            self.follow_output();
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
            ClickTarget::ToggleCollapse(index) => {
                if let Some(TreeRow::Workspace { workspace, .. }) = self.rows.get(index).cloned() {
                    self.toggle_collapse(&workspace.id);
                    return Action::Redraw;
                }
                Action::None
            }
            ClickTarget::SidebarRow(index) => {
                if let Some(row) = self.rows.get(index).cloned() {
                    match row {
                        TreeRow::Gap => return Action::None,
                        TreeRow::Workspace { workspace, collapsed, .. } => {
                            if !collapsed {
                                if let Some(i) = self.rows.iter().position(|r| matches!(r,
                                    TreeRow::Agent { agent, .. } if agent.workspace == workspace.id)) {
                                    self.selected = i;
                                } else {
                                    self.selected = index;
                                }
                            } else {
                                self.selected = index;
                            }
                        }
                        TreeRow::Agent { .. } => self.selected = index,
                    }
                    self.follow_output();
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
                    Some(InputAction::Reply { agent_id, text }) => Action::Reply { agent_id, text },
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
                "left" => {
                    if let Some(ws) = self.selected_workspace() {
                        self.collapse_workspace(&ws);
                    }
                    Action::Redraw
                }
                "right" => {
                    if let Some(ws) = self.selected_workspace() {
                        self.expand_workspace(&ws);
                    }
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
