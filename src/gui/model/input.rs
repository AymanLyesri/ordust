use super::{Action, Focus, GuiState, InputAction};
use std::env;
use std::path::PathBuf;

impl GuiState {
    pub fn handle_input_enter(&mut self) -> Option<InputAction> {
        if let Some(parent_id) = self.prompt_spawn_child.take() {
            let name = if self.input.trim().is_empty() { "child".into() } else { self.input.trim().to_string() };
            self.input.clear();
            self.close_slash();
            self.focus = Focus::Sidebar;
            self.status_line.clear();
            return Some(InputAction::SpawnChild { parent_id, name });
        }
        if self.prompt_dir.take().is_some() {
            let raw = self.input.trim();
            let path = if raw.is_empty() {
                env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            } else {
                PathBuf::from(raw)
            };
            self.input.clear();
            self.close_slash();
            self.focus = Focus::Sidebar;
            return Some(InputAction::NewWorkspace { path });
        }
        let prompt = self.input.trim().to_string();
        if prompt.is_empty() {
            self.close_slash();
            return None;
        }
        if prompt.starts_with('/') && !prompt.contains('\n') {
            self.close_slash();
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
                self.close_slash();
                return Some(InputAction::Approve { agent_id: id, allow });
            }
            return None;
        }
        self.input.clear();
        self.close_slash();
        self.close_mention();
        let agent_id = self.selected_agent()?.id.clone();
        let blocked = self.selected_agent().is_some_and(|a| a.status == "blocked");
        self.record_prompt(&agent_id, &prompt);
        if blocked {
            Some(InputAction::Reply { agent_id, text: prompt })
        } else {
            Some(InputAction::Submit { agent_id, prompt })
        }
    }

    pub(super) fn slash_command(&mut self, raw: &str) -> Action {
        let (cmd, arg) = match raw.split_once(char::is_whitespace) {
            Some((c, a)) => (c, a.trim()),
            None => (raw, ""),
        };
        self.input.clear();
        self.close_slash();
        let agent_id = self.selected_agent().map(|a| a.id.clone());
        match cmd {
            "/new" | "/clear" => match agent_id {
                Some(agent_id) => Action::NewSession { agent_id },
                None => {
                    self.status_line = "no agent selected".into();
                    Action::Redraw
                }
            },
            "/compact" => match agent_id {
                Some(agent_id) => Action::Compact { agent_id },
                None => {
                    self.status_line = "no agent selected".into();
                    Action::Redraw
                }
            },
            "/model" => match agent_id {
                None => {
                    self.status_line = "no agent selected".into();
                    Action::Redraw
                }
                Some(agent_id) => match arg {
                    "" => {
                        if self.open_model_picker() {
                            Action::Redraw
                        } else {
                            self.status_line = format!("model: {} (use /model <name>, /model default clears)", self.effective_model());
                            Action::Redraw
                        }
                    }
                    "default" | "reset" => Action::SetModel { agent_id, model: None },
                    name => Action::SetModel { agent_id, model: Some(name.to_string()) },
                },
            },
            "/profile" => match agent_id {
                None => {
                    self.status_line = "no agent selected".into();
                    Action::Redraw
                }
                Some(agent_id) => match arg {
                    "" => {
                        let agent = self.selected_agent().cloned();
                        let profile = agent.as_ref().map(|a| a.profile.as_str())
                            .filter(|p| !p.is_empty()).unwrap_or(crate::profiles::DEFAULT_PROFILE);
                        let cwd = agent.as_ref().map(|a| std::path::Path::new(&a.cwd))
                            .unwrap_or_else(|| std::path::Path::new("."));
                        self.status_line = crate::profiles::profile_summary(profile, cwd);
                        Action::Redraw
                    }
                    name => Action::SetProfile { agent_id, profile: name.to_string() },
                },
            },
            "/export" => match agent_id {
                Some(agent_id) => Action::Export { agent_id },
                None => {
                    self.status_line = "no agent selected".into();
                    Action::Redraw
                }
            },
            "/verify" => match self.selected_workspace() {
                Some(workspace_id) => Action::VerifyWorkspace { workspace_id },
                None => {
                    self.status_line = "no workspace selected".into();
                    Action::Redraw
                }
            },
            "/land" => {
                let workspace = self.selected_workspace();
                match workspace {
                    Some(workspace_id) => {
                        let message = if arg.is_empty() {
                            format!("ordust: land {}", super::workspaces::today())
                        } else {
                            arg.to_string()
                        };
                        Action::LandWorkspace { workspace_id, message }
                    }
                    None => {
                        self.status_line = "no workspace selected".into();
                        Action::Redraw
                    }
                }
            }
            "/theme" => Action::SetTheme { raw: arg.to_string() },
            "/font" => Action::SetFont { raw: arg.to_string() },
            "/reload" => match arg.to_ascii_lowercase().as_str() {
                "" => Action::Reload { force: false },
                "now" | "force" => Action::Reload { force: true },
                _ => {
                    self.status_line = format!("reload: unknown argument {} (try /reload [now|force])", arg);
                    Action::Redraw
                }
            },
            "/help" => {
                self.status_line = "commands: /new /clear /compact /model <name> /profile [name] /export /verify /land [message] /theme [dark|light] /font [size|+|-|reset] /reload [now|force] /help".into();
                Action::Redraw
            }
            other => {
                self.status_line = format!("unknown command {} (try /new, /compact, /model <name>, /help)", other);
                Action::Redraw
            }
        }
    }
}
