use super::{Action, Focus, GuiState, InputAction};
use std::env;
use std::path::PathBuf;

impl GuiState {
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
        if prompt.starts_with('/') {
            return Some(InputAction::Slash(self.slash_command(&prompt)));
        }
        if let Some(id) = self.selected_agent().filter(|a| a.pending_approval.is_some()).map(|a| a.id.clone()) {
            let decision = match prompt.to_ascii_lowercase().as_str() {
                "y" | "yes" => Some(true),
                "n" | "no" => Some(false),
                _ => None,
            };
            if let Some(allow) = decision {
                self.input.clear();
                return Some(InputAction::Approve { agent_id: id, allow });
            }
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

    fn slash_command(&mut self, raw: &str) -> Action {
        let Some(agent_id) = self.selected_agent().map(|a| a.id.clone()) else {
            self.input.clear();
            self.status_line = "no agent selected".into();
            return Action::Redraw;
        };
        let (cmd, arg) = match raw.split_once(char::is_whitespace) {
            Some((c, a)) => (c, a.trim()),
            None => (raw, ""),
        };
        self.input.clear();
        match cmd {
            "/new" | "/clear" => Action::NewSession { agent_id },
            "/compact" => Action::Compact { agent_id },
            "/model" => match arg {
                "" => {
                    self.status_line = format!("model: {} (use /model <name>, /model default clears)", self.effective_model());
                    Action::Redraw
                }
                "default" | "reset" => Action::SetModel { agent_id, model: None },
                name => Action::SetModel { agent_id, model: Some(name.to_string()) },
            },
            other => {
                self.status_line = format!("unknown command {} (try /new, /compact, /model <name>)", other);
                Action::Redraw
            }
        }
    }
}
