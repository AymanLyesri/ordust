use super::{context_tokens_with_ratio, messages_to_lines, Action, Focus, GuiState};
use crate::{load_session_history, Agent, Message, SessionInfo};
use std::fs;
use std::path::{Path, PathBuf};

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

impl GuiState {
    pub fn open_history(&mut self, sessions: Vec<SessionInfo>) -> bool {
        if sessions.is_empty() {
            return false;
        }
        self.history_sessions = sessions;
        self.history_selected = 0;
        self.history_open = true;
        self.input.clear();
        self.focus = Focus::Sidebar;
        true
    }

    pub fn close_history(&mut self) {
        self.history_open = false;
        self.history_sessions.clear();
        self.history_selected = 0;
    }

    pub fn history_selected_file(&self) -> Option<String> {
        self.history_sessions.get(self.history_selected).map(|s| s.file.clone())
    }

    pub fn move_history(&mut self, delta: isize) {
        if self.history_sessions.is_empty() {
            return;
        }
        let len = self.history_sessions.len() as isize;
        self.history_selected = (self.history_selected as isize + delta).clamp(0, len - 1) as usize;
    }

    pub fn reload_transcript(&mut self, agent_id: &str) {
        let history = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| agent_history(&self.state_dir, a))
            .unwrap_or_else(|| load_session_history(&self.state_dir, agent_id));
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio).unwrap_or(1.0);
        self.history_tokens.insert(agent_id.to_string(), context_tokens_with_ratio(&history, ratio));
        self.transcripts.insert(agent_id.to_string(), messages_to_lines(&history));
        self.clear_selection();
        self.close_search();
        self.follow_output();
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
