use super::{GuiState, INPUT_HEIGHT};

pub const PROMPT_HISTORY_LIMIT: usize = 100;

impl GuiState {
    pub fn set_input(&mut self, text: String) {
        self.input = text;
        self.history_index = None;
        self.refresh_slash();
        self.refresh_mention();
    }

    pub fn input_row_height(&self) -> f32 {
        let lines = self.input.split('\n').count().clamp(1, 4);
        INPUT_HEIGHT + (lines - 1) as f32 * 18.0
    }

    pub fn record_prompt(&mut self, agent_id: &str, prompt: &str) {
        if prompt.trim().is_empty() {
            return;
        }
        let list = self.prompt_history.entry(agent_id.to_string()).or_default();
        if list.last().map(String::as_str) != Some(prompt) {
            list.push(prompt.to_string());
            if list.len() > PROMPT_HISTORY_LIMIT {
                let overflow = list.len() - PROMPT_HISTORY_LIMIT;
                list.drain(0..overflow);
            }
        }
        self.history_index = None;
        self.history_draft.clear();
        self.drafts.remove(agent_id);
    }

    pub fn history_prev(&mut self) {
        let Some(agent_id) = self.selected_agent().map(|a| a.id.clone()) else { return };
        let history = self.prompt_history.get(&agent_id).cloned().unwrap_or_default();
        if history.is_empty() {
            return;
        }
        let next = match self.history_index {
            None => {
                self.history_draft = self.input.clone();
                history.len() - 1
            }
            Some(i) => i.saturating_sub(1).min(history.len() - 1),
        };
        self.history_index = Some(next);
        self.input = history[next].clone();
        self.refresh_slash();
        self.refresh_mention();
    }

    pub fn history_next(&mut self) {
        let Some(agent_id) = self.selected_agent().map(|a| a.id.clone()) else { return };
        let history = self.prompt_history.get(&agent_id).cloned().unwrap_or_default();
        match self.history_index {
            None => return,
            Some(i) if i + 1 < history.len() => {
                self.history_index = Some(i + 1);
                self.input = history[i + 1].clone();
            }
            Some(_) => {
                self.history_index = None;
                self.input = self.history_draft.clone();
            }
        }
        self.refresh_slash();
        self.refresh_mention();
    }

    pub fn prompt_history_len(&self, agent_id: &str) -> usize {
        self.prompt_history.get(agent_id).map(Vec::len).unwrap_or(0)
    }

    pub fn switch_selected_agent(&mut self, old_agent: Option<String>) {
        let new_agent = self.selected_agent().map(|a| a.id.clone());
        if old_agent == new_agent {
            return;
        }
        if self.free_input() && self.focus == super::Focus::Input {
            if let Some(old) = old_agent {
                if self.input.is_empty() {
                    self.drafts.remove(&old);
                } else {
                    self.drafts.insert(old, self.input.clone());
                }
            }
        }
        self.history_index = None;
        self.close_slash();
        self.close_mention();
        self.input = new_agent
            .and_then(|id| self.drafts.get(&id).cloned())
            .filter(|_| self.free_input())
            .unwrap_or_default();
    }
}
