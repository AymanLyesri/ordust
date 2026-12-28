use super::{context_tokens_with_ratio, messages_to_lines, Action, Focus, GuiState};
use crate::{load_session_history, Agent, Message, SessionInfo};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) fn agent_history(state_dir: &Path, agent: &Agent) -> Vec<Message> {
    let path = PathBuf::from(&agent.session_file);
    if !agent.session_file.is_empty() && path.is_file() {
        if let Ok(raw) = fs::read_to_string(&path) {
            return raw.lines().rev()
                .find_map(|line| serde_json::from_str::<Vec<Message>>(line).ok())
                .unwrap_or_default();
        }
    }
    load_session_history(state_dir, &agent.id)
}

pub fn session_metadata(file: &str) -> String {
    let Ok(meta) = fs::metadata(file) else { return String::new() };
    let size = meta.len();
    let size_text = if size < 1024 {
        format!("{} B", size)
    } else if size < 1024 * 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
    };
    let age = meta.modified().ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| {
            let s = d.as_secs();
            if s < 60 { format!("{}s ago", s) }
            else if s < 3600 { format!("{}m ago", s / 60) }
            else if s < 86400 { format!("{}h ago", s / 3600) }
            else { format!("{}d ago", s / 86400) }
        });
    match age {
        Some(age) => format!("{} · {}", size_text, age),
        None => size_text,
    }
}

impl GuiState {
    pub fn open_history(&mut self, sessions: Vec<SessionInfo>) -> bool {
        if sessions.is_empty() {
            return false;
        }
        self.history_sessions = sessions;
        self.history_selected = 0;
        self.history_open = true;
        self.history_query.clear();
        self.history_search = false;
        self.history_rename = None;
        self.input.clear();
        self.focus = Focus::Sidebar;
        true
    }

    pub fn close_history(&mut self) {
        self.history_open = false;
        self.history_sessions.clear();
        self.history_selected = 0;
        self.history_query.clear();
        self.history_search = false;
        self.history_rename = None;
        self.input.clear();
    }

    pub fn history_visible(&self) -> Vec<SessionInfo> {
        let q = self.history_query.trim().to_lowercase();
        self.history_sessions.iter()
            .filter(|s| q.is_empty()
                || s.name.to_lowercase().contains(&q)
                || s.preview.to_lowercase().contains(&q)
                || s.file.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub fn history_selected_file(&self) -> Option<String> {
        let visible = self.history_visible();
        visible.get(self.history_selected.min(visible.len().saturating_sub(1)))
            .map(|s| s.file.clone())
    }

    pub fn history_is_current(&self, file: &str) -> bool {
        self.selected_agent().is_some_and(|a| a.session_file == file || a.session_file.ends_with(file))
    }

    pub fn refresh_history(&mut self, sessions: Vec<SessionInfo>) {
        if sessions.is_empty() {
            self.close_history();
            return;
        }
        self.history_sessions = sessions;
        let len = self.history_visible().len();
        if len == 0 {
            self.history_selected = 0;
        } else {
            self.history_selected = self.history_selected.min(len - 1);
        }
    }

    pub fn move_history(&mut self, delta: isize) {
        let len = self.history_visible().len();
        if len == 0 {
            self.history_selected = 0;
            return;
        }
        self.history_selected = (self.history_selected as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    pub fn start_history_search(&mut self) {
        self.history_search = true;
        self.history_query.clear();
        self.history_selected = 0;
    }

    pub fn close_history_search(&mut self) {
        self.history_search = false;
        self.history_query.clear();
        self.history_selected = 0;
    }

    pub fn history_query_push(&mut self, text: &str) {
        self.history_query.push_str(text);
        self.history_selected = 0;
    }

    pub fn history_query_backspace(&mut self) {
        self.history_query.pop();
        self.history_selected = 0;
    }

    pub fn start_history_rename(&mut self) -> Action {
        let Some(file) = self.history_selected_file() else { return Action::Redraw };
        let stem = Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.history_rename = Some(file);
        self.input = stem;
        self.status_line = "rename session: enter new name".into();
        Action::Redraw
    }

    pub fn history_rename_push(&mut self, text: &str) {
        self.input.push_str(text);
    }

    pub fn history_rename_backspace(&mut self) {
        self.input.pop();
    }

    pub fn cancel_history_rename(&mut self) {
        self.history_rename = None;
        self.input.clear();
        self.status_line.clear();
    }

    pub fn handle_history_rename_enter(&mut self) -> Action {
        let Some(file) = self.history_rename.take() else { return Action::Redraw };
        let name = self.input.trim().to_string();
        self.input.clear();
        self.status_line.clear();
        if name.is_empty() {
            return Action::Redraw;
        }
        let agent_id = match self.selected_agent().map(|a| a.id.clone()) {
            Some(id) => id,
            None => return Action::Redraw,
        };
        Action::RenameSession { agent_id, file, name }
    }

    pub fn reload_transcript(&mut self, agent_id: &str) {
        let is_selected = self.selected_agent().is_some_and(|a| a.id == agent_id);
        let follow = self.auto_follow;
        let history = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| agent_history(&self.state_dir, a))
            .unwrap_or_else(|| load_session_history(&self.state_dir, agent_id));
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio).unwrap_or(1.0);
        self.history_tokens.insert(agent_id.to_string(), context_tokens_with_ratio(&history, ratio));
        self.transcripts.insert(agent_id.to_string(), messages_to_lines(&history));
        self.clear_selection();
        self.search_open = false;
        self.search_query.clear();
        self.search_index = 0;
        self.auto_follow = follow;
        if is_selected && follow {
            self.follow_output();
        }
    }

    pub fn start_rename(&mut self) -> Action {
        let Some((id, name)) = self.selected_agent().map(|a| (a.id.clone(), a.name.clone())) else {
            return Action::Redraw;
        };
        self.prompt_rename = Some(id);
        self.input = name;
        self.focus = Focus::Input;
        self.status_line = "rename agent: enter new name".into();
        Action::Redraw
    }

    pub fn handle_rename_enter(&mut self) -> Option<Action> {
        let id = self.prompt_rename.take()?;
        let name = self.input.trim().to_string();
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line.clear();
        if name.is_empty() {
            None
        } else {
            Some(Action::Rename { agent_id: id, name })
        }
    }
}
