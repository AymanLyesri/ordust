use crate::{
    create_workspace, load_session_history, reconcile_stale_status, Agent, Config, Engine, EngineEvent,
    Message, State, Workspace,
};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::backend::Backend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};
use ratatui::{Frame, Terminal};
use std::collections::HashMap;
use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

pub const HELP: &str = "Tab focus | Up/Down j/k move | PgUp/PgDn scroll | w new workspace | Enter submit | Esc cancel | q/Ctrl-C quit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Input,
}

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

#[derive(Clone, Debug)]
pub struct TranscriptLine {
    pub kind: TranscriptKind,
    pub text: String,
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

pub struct TuiState {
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

impl TuiState {
    pub fn new(state: State, state_dir: &Path) -> Self {
        Self::with_model(state, state_dir, "")
    }

    pub fn with_model(state: State, state_dir: &Path, model: &str) -> Self {
        let mut transcripts = HashMap::new();
        for agent in &state.agents {
            let history = load_session_history(state_dir, &agent.id);
            transcripts.insert(agent.id.clone(), messages_to_lines(&history));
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
        self.scroll = (self.scroll as isize).saturating_add(delta).max(0) as usize;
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

    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.kind != KeyEventKind::Press {
            return Action::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c' | 'd') => return Action::Quit,
                _ => {}
            }
        }
        match key.code {
            KeyCode::Tab => {
                self.toggle_focus();
                return Action::Redraw;
            }
            KeyCode::PageUp => {
                self.scroll_transcript(-5);
                return Action::Redraw;
            }
            KeyCode::PageDown => {
                self.scroll_transcript(5);
                return Action::Redraw;
            }
            KeyCode::Esc => {
                if self.prompt_dir.take().is_some() {
                    self.input.clear();
                    self.status_line.clear();
                }
                self.focus = Focus::Sidebar;
                return Action::Redraw;
            }
            KeyCode::Enter => {
                return match self.handle_input_enter() {
                    Some(InputAction::Submit { agent_id, prompt }) => Action::Submit { agent_id, prompt },
                    Some(InputAction::NewWorkspace { path }) => Action::NewWorkspace { path },
                    None => Action::Redraw,
                };
            }
            _ => {}
        }
        if self.focus == Focus::Sidebar {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.move_selection(-1);
                    Action::Redraw
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.move_selection(1);
                    Action::Redraw
                }
                KeyCode::Char('q') => Action::Quit,
                KeyCode::Char('w') => {
                    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                    self.start_new_workspace(&cwd);
                    Action::Redraw
                }
                _ => Action::None,
            }
        } else {
            match key.code {
                KeyCode::Backspace => {
                    self.input.pop();
                    Action::Redraw
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.input.push(c);
                    Action::Redraw
                }
                _ => Action::None,
            }
        }
    }

    pub fn render(&self, frame: &mut Frame) {
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(1), Constraint::Length(1)])
            .split(frame.area());
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(30), Constraint::Min(0)])
            .split(layout[0]);

        let items: Vec<ListItem> = self.rows.iter().map(|row| match row {
            TreeRow::Workspace(ws) => ListItem::new(format!("▸ {} ({})", ws.name, ws.path)),
            TreeRow::Agent { agent, depth } => {
                let queued = match self.queued.get(&agent.id).copied().filter(|&n| n > 0) {
                    Some(n) => format!("  {} queued", n),
                    None => String::new(),
                };
                ListItem::new(format!(
                    "{}{} {}{}",
                    "  ".repeat(depth + 1),
                    status_glyph(&agent.status),
                    agent.name,
                    queued
                ))
            }
        }).collect();
        let list = List::new(items)
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("");
        let mut list_state = ListState::default();
        list_state.select(Some(self.selected));
        frame.render_stateful_widget(list, cols[0], &mut list_state);

        let lines: Vec<Line> = self.transcript_lines();
        let title = match self.selected_agent() {
            Some(a) => format!(" {} [{}] ", a.name, a.status),
            None => " Transcript ".into(),
        };
        let para = Paragraph::new(lines)
            .block(Block::default().title(title))
            .scroll((self.scroll as u16, 0));
        frame.render_widget(para, cols[1]);

        let prompt = if self.prompt_dir.is_some() {
            format!("dir> {}", self.input)
        } else {
            format!("> {}", self.input)
        };
        let input_style = if self.focus == Focus::Input {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(prompt).style(input_style), layout[1]);
        let footer = format!("model: {} | {}", self.model, HELP);
        frame.render_widget(Paragraph::new(footer).style(Style::default().fg(Color::DarkGray)), layout[2]);
    }

    fn transcript_lines(&self) -> Vec<Line<'static>> {
        let agent_id = match self.selected_agent() {
            Some(a) => a.id.as_str(),
            None => return vec![Line::from("Press w to create a workspace")],
        };
        let lines = self.transcripts.get(agent_id).map(Vec::as_slice).unwrap_or(&[]);
        lines.iter().map(|l| {
            let (prefix, color) = match l.kind {
                TranscriptKind::User => ("you: ", Color::Green),
                TranscriptKind::Assistant => ("", Color::Reset),
                TranscriptKind::ToolCall => ("tool ", Color::Cyan),
                TranscriptKind::ToolResult => ("result ", Color::DarkGray),
                TranscriptKind::Error => ("error: ", Color::Red),
            };
            Line::from(vec![
                ratatui::text::Span::styled(prefix, Style::default().fg(color)),
                ratatui::text::Span::raw(l.text.clone()),
            ])
        }).collect()
    }
}

fn status_glyph(status: &str) -> &'static str {
    match status {
        "working" => "⟳",
        "done" => "✓",
        "error" => "✗",
        "idle" => "○",
        _ => "·",
    }
}

fn tree_rows(state: &State) -> Vec<TreeRow> {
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

fn messages_to_lines(messages: &[Message]) -> Vec<TranscriptLine> {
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

fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head: String = chars[..max].iter().collect();
    format!("{}…", head)
}

pub fn tui_main(config: Config, state_dir: PathBuf) -> Result<(), String> {
    let state = reconcile_stale_status(&state_dir)?;
    let (engine, rx) = Engine::new(config.clone(), state.clone(), state_dir.clone());
    let mut view = TuiState::with_model(state, &state_dir, &config.model);

    enable_raw_mode().map_err(|e| format!("cannot enable raw mode: {}", e))?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).map_err(|e| format!("cannot enter alternate screen: {}", e))?;
    let mut terminal = Terminal::new(ratatui::backend::CrosstermBackend::new(stdout))
        .map_err(|e| format!("cannot create terminal: {}", e))?;
    let result = tui_loop(&mut terminal, &mut view, &engine, &rx, &state_dir);
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    result
}

fn tui_loop<B: Backend>(
    terminal: &mut Terminal<B>,
    view: &mut TuiState,
    engine: &Engine,
    rx: &mpsc::Receiver<(String, EngineEvent)>,
    state_dir: &Path,
) -> Result<(), String> {
    terminal.draw(|f| view.render(f)).map_err(|e| format!("cannot draw: {}", e))?;
    loop {
        let mut dirty = false;
        if event::poll(Duration::from_millis(50)).map_err(|e| format!("event poll failed: {}", e))? {
            if let Ok(Event::Key(key)) = event::read() {
                match view.handle_key(key) {
                    Action::Quit => return Ok(()),
                    Action::None => {}
                    Action::Redraw => dirty = true,
                    Action::Submit { agent_id, prompt } => {
                        match engine.submit(&agent_id, &prompt) {
                            Ok(true) => view.status_line = format!("submitted to {}", view.state.agents.iter()
                                .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                            Ok(false) => view.status_line = "prompt queued until current turn ends".into(),
                            Err(e) => view.status_line = e,
                        }
                        dirty = true;
                    }
                    Action::NewWorkspace { path } => {
                        let mut state = engine.rt.state.lock().unwrap();
                        match create_workspace(state_dir, &mut state, &path) {
                            Ok(a) => {
                                view.refresh_state(state.clone());
                                view.select_agent(&a.id);
                                view.status_line = format!("created workspace {}", a.name);
                            }
                            Err(e) => view.status_line = e,
                        }
                        dirty = true;
                    }
                }
            }
        }
        let mut got_event = false;
        while let Ok((id, ev)) = rx.try_recv() {
            view.apply_event(&id, &ev);
            got_event = true;
        }
        if got_event {
            view.refresh_state(engine.rt.state.lock().unwrap().clone());
            dirty = true;
        }
        view.sync_queued(engine.queued_counts());
        if dirty {
            terminal.draw(|f| view.render(f)).map_err(|e| format!("cannot draw: {}", e))?;
        }
    }
}
