use crate::gui::model::Action;
use crate::EngineEvent;
use gpui::{ClipboardItem, Context, Window};
use std::thread;

impl super::GuiView {
    pub(super) fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.model.theme();
        self.theme.apply(window, cx);
        self.persist_ui();
    }

    pub(super) fn persist_ui(&mut self) {
        if let Ok(mut st) = self.engine.rt.state.lock() {
            st.ui = self.model.state.ui.clone();
            let _ = crate::save_state(&self.engine.rt.state_dir, &st);
        }
    }

    pub(super) fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::None | Action::Redraw => {}
            Action::Quit => {
                self.engine.cancel_all();
                cx.quit();
            }
            Action::Submit { agent_id, prompt } => {
                let status = match self.engine.submit(&agent_id, &prompt) {
                    Ok(true) => format!("submitted to {}", self.model.state.agents.iter()
                        .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                    Ok(false) => "prompt queued: redirects after current model step".into(),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::Reply { agent_id, text } => {
                let status = match self.engine.reply(&agent_id, &text) {
                    Ok(_) => format!("replied to {}", self.model.state.agents.iter()
                        .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                    Err(e) => e,
                };
                self.model.status_line = status;
                let value = self.model.input.clone();
                self.sync_input_state(&value, window, cx);
            }
            Action::PickFolder => {
                let tx = self.picker_tx.clone();
                self.model.status_line = "pick a folder…".into();
                thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        let _ = tx.send(path);
                    }
                });
            }
            Action::NewWorkspace { path } => {
                let status = match self.engine.add_workspace(&path) {
                    Ok(agent) => {
                        let name = agent.name.clone();
                        let id = agent.id.clone();
                        let state = self.engine.rt.state.lock().unwrap().clone();
                        self.model.refresh_state(state);
                        self.model.collapsed.remove(&agent.workspace);
                        self.model.rebuild_rows();
                        self.model.select_agent(&id);
                        format!("created workspace {}", name)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::AddAgent { workspace_id } => {
                let status = match self.engine.add_agent(&workspace_id) {
                    Ok(agent) => {
                        let id = agent.id.clone();
                        let name = agent.name.clone();
                        let ws = agent.workspace.clone();
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.collapsed.remove(&ws);
                        self.model.rebuild_rows();
                        self.model.select_agent(&id);
                        format!("added agent {} to workspace", name)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::RenameWorkspace { workspace_id, name } => {
                let status = match self.engine.rename_workspace(&workspace_id, &name) {
                    Ok(saved) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        format!("renamed workspace to {}", saved)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::RemoveWorkspace { workspace_id } => {
                let name = self.model.state.workspaces.iter().find(|w| w.id == workspace_id)
                    .map(|w| w.name.clone()).unwrap_or_else(|| workspace_id.clone());
                let status = match self.engine.remove_workspace(&workspace_id) {
                    Ok(()) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.remove_workspace_from_view(&workspace_id);
                        self.model.sync_queued(self.engine.queued_counts());
                        format!("removed workspace {}", name)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::WorkspaceDelete { workspace_id } => {
                let next = self.model.start_workspace_remove_for(&workspace_id);
                self.perform(next, window, cx);
                return;
            }
            Action::RevertBefore { agent_id, message_index } => {
                let status = match self.engine.revert_before(&agent_id, message_index) {
                    Ok(notice) => notice,
                    Err(e) => {
                        self.model.apply_event(&agent_id, &EngineEvent::Notice(format!("cannot revert: {}", e)));
                        e
                    }
                };
                self.model.status_line = status;
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                self.model.reload_transcript(&agent_id);
                self.model.follow_output();
                self.apply_scroll_offset();
            }
            Action::WorktreeWorkspace { repo, branch } => {
                let status = match self.engine.create_worktree_workspace(&repo, &branch) {
                    Ok(agent) => {
                        let id = agent.id.clone();
                        let ws = agent.workspace.clone();
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.collapsed.remove(&ws);
                        self.model.rebuild_rows();
                        self.model.select_agent(&id);
                        format!("created worktree workspace {}", branch)
                    }
                    Err(e) => {
                        if let Some(id) = self.model.selected_agent().map(|a| a.id.clone()) {
                            self.model.apply_event(&id, &EngineEvent::Error(e.clone()));
                        }
                        e
                    }
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::OpenEditor { workspace_id } => {
                let path = self.model.state.workspaces.iter().find(|w| w.id == workspace_id)
                    .map(|w| w.path.clone());
                self.model.status_line = match path {
                    Some(p) => match crate::open_workspace_editor(&self.engine.rt.config, &p) {
                        Ok(editor) => format!("opened {} in {}", crate::gui::model::compact_path(&p, 48), editor),
                        Err(e) => {
                            if let Some(id) = self.model.selected_agent().map(|a| a.id.clone()) {
                                self.model.apply_event(&id, &EngineEvent::Error(e.clone()));
                            }
                            e
                        }
                    },
                    None => format!("unknown workspace {}", workspace_id),
                };
            }
            Action::Approve { agent_id, allow } => {
                let result = self.engine.approve(&agent_id, allow);
                self.model.status_line = match &result {
                    Ok(_) => if allow { "approved".into() } else { "denied by user".into() },
                    Err(e) => e.clone(),
                };
                if result.is_ok() {
                    self.model.input.clear();
                    let state = self.engine.rt.state.lock().unwrap().clone();
                    self.model.refresh_state(state);
                }
                self.sync_input_state("", window, cx);
            }
            Action::SetWorkspacePrompt { workspace_id, prompt } => {
                self.model.set_workspace_prompt(&workspace_id, &prompt);
                self.model.status_line = if prompt.trim().is_empty() {
                    "cleared workspace system prompt".into()
                } else {
                    "updated workspace system prompt".into()
                };
                self.sync_input_state("", window, cx);
            }
            Action::SetModel { agent_id, model } => {
                let status = match self.engine.set_model(&agent_id, model.as_deref()) {
                    Ok(effective) => format!("model: {}", effective),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                self.model.refresh_context_cap(&self.engine.rt.config);
            }
            Action::SetProfile { agent_id, profile } => {
                match self.engine.set_profile(&agent_id, &profile) {
                    Ok(()) => {
                        self.model.status_line = format!("profile: {}", profile);
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                    }
                    Err(e) => {
                        self.model.apply_event(&agent_id, &EngineEvent::Notice(e.clone()));
                        self.model.status_line = e;
                    }
                }
            }
            Action::Compact { agent_id } => {
                let status = match self.engine.compact(&agent_id) {
                    Ok(true) => "compacted history".into(),
                    Ok(false) => "nothing to compact".into(),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                self.model.reload_tokens(&agent_id);
            }
            Action::Copy => {
                let selected = super::clean_selected_text(&gpui_base::TextSelection::selected_text(window, cx));
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    self.model.status_line = "copied".into();
                } else {
                    let text = self.model.copied_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.model.status_line = if self.model.selection.is_some() {
                        "copied selected lines".into()
                    } else {
                        "copied last assistant message".into()
                    };
                }
            }
            Action::NewSession { agent_id } => {
                let result = self.engine.new_session(&agent_id);
                self.model.status_line = match result {
                    Ok(archive) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.reload_transcript(&agent_id);
                        self.model.follow_output();
                        self.apply_scroll_offset();
                        if archive.is_empty() {
                            "started new session".into()
                        } else {
                            format!("started new session (archived {})", archive)
                        }
                    }
                    Err(e) => e,
                };
            }
            Action::OpenHistory { agent_id } => {
                self.model.status_line = match self.engine.list_sessions(&agent_id) {
                    Ok(sessions) => {
                        if self.model.open_history(sessions) {
                            "sessions: Up/Down select, Enter load, Esc close".into()
                        } else {
                            "no sessions found".into()
                        }
                    }
                    Err(e) => e,
                };
            }
            Action::UseSession { agent_id, file } => {
                self.model.status_line = match self.engine.use_session(&agent_id, &file) {
                    Ok(()) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.reload_transcript(&agent_id);
                        self.model.follow_output();
                        self.apply_scroll_offset();
                        format!("loaded session {}", file)
                    }
                    Err(e) => e,
                };
            }
            Action::DeleteSession { agent_id, file } => {
                self.model.status_line = match self.engine.delete_session(&agent_id, &file) {
                    Ok(()) => {
                        self.refresh_history_sessions(&agent_id);
                        format!("deleted session {}", file)
                    }
                    Err(e) => e,
                };
            }
            Action::RenameSession { agent_id, file, name } => {
                self.model.status_line = match self.engine.rename_session(&agent_id, &file, &name) {
                    Ok(saved) => {
                        self.refresh_history_sessions(&agent_id);
                        format!("renamed session to {}", saved)
                    }
                    Err(e) => e,
                };
            }
            Action::ExportSession { agent_id, file } => {
                self.model.status_line = match self.engine.export_session(&agent_id, &file) {
                    Ok(path) => {
                        let notice = format!("exported {}", path.display());
                        self.model.apply_event(&agent_id, &crate::EngineEvent::Notice(notice.clone()));
                        notice
                    }
                    Err(e) => e,
                };
            }
            Action::Rename { agent_id, name } => {
                self.model.status_line = match self.engine.rename(&agent_id, &name) {
                    Ok(()) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        format!("renamed agent to {}", name)
                    }
                    Err(e) => e,
                };
            }
            Action::Export { agent_id } => {
                self.model.status_line = match self.engine.export_markdown(&agent_id) {
                    Ok(path) => {
                        let notice = format!("exported {}", path.display());
                        self.model.apply_event(&agent_id, &crate::EngineEvent::Notice(notice.clone()));
                        notice
                    }
                    Err(e) => e,
                };
            }
            Action::SetAcceptanceCmd { workspace_id, cmd } => {
                self.model.status_line = match self.engine.set_acceptance_cmd(&workspace_id, &cmd) {
                    Ok(()) => if cmd.is_empty() { "cleared acceptance command".into() } else { "updated acceptance command".into() },
                    Err(e) => e,
                };
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
            }
            Action::VerifyWorkspace { workspace_id } => {
                self.model.status_line = match self.engine.verify_workspace(&workspace_id, false) {
                    Ok(r) => {
                        let name = self.model.state.workspaces.iter().find(|w| w.id == workspace_id)
                            .map(|w| w.name.as_str()).unwrap_or(&workspace_id);
                        if r.cached {
                            format!("verify passed (cached) for {}", name)
                        } else if r.status == "passed" {
                            format!("verify passed for {}", name)
                        } else {
                            format!("verify failed for {}: {}", name,
                                crate::gui::model::shorten(&r.output_tail.replace(['\r', '\n'], " "), 120))
                        }
                    }
                    Err(e) => e,
                };
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
            }
            Action::LandWorkspace { workspace_id, message } => {
                self.model.status_line = match self.engine.land_workspace(&workspace_id, &message) {
                    Ok(summary) => summary,
                    Err(e) => format!("land failed: {}", e),
                };
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
            }
            Action::Cancel { agent_id } => {
                self.model.status_line = match self.engine.cancel(&agent_id) {
                    Ok(true) => "cancelled turn".into(),
                    Ok(false) => "no active turn to cancel".into(),
                    Err(e) => e,
                };
            }
            Action::CancelSubtree { agent_id } => {
                self.model.status_line = match self.engine.cancel_subtree(&agent_id) {
                    Ok(0) => "no active turns in subtree".into(),
                    Ok(n) => format!("cancelled {} active turns in subtree", n),
                    Err(e) => e,
                };
            }
            Action::SpawnChild { parent_id, name } => {
                self.model.status_line = match self.engine.spawn_child(&parent_id, &name, None) {
                    Ok(child) => {
                        let id = child.id.clone();
                        let child_name = child.name.clone();
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.rebuild_rows();
                        self.model.select_agent(&id);
                        self.model.sync_queued(self.engine.queued_counts());
                        self.model.sync_queued_prompts(self.engine.queued_prompts());
                        format!("spawned child agent {}", child_name)
                    }
                    Err(e) => e,
                };
            }
            Action::Remove { agent_id } => {
                let name = self.model.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.clone()).unwrap_or_else(|| agent_id.clone());
                self.model.status_line = match self.engine.remove(&agent_id) {
                    Ok(()) => {
                        self.model.remove_from_view(&agent_id);
                        self.model.sync_queued(self.engine.queued_counts());
                        format!("removed agent {}", name)
                    }
                    Err(e) => e,
                };
            }
            Action::ToggleInspect => {
                self.model.toggle_inspect();
                cx.notify();
            }
            Action::SetTheme { raw } => {
                self.model.status_line = match self.model.set_theme_mode(&raw) {
                    Ok(mode) => format!("theme: {}", mode.as_str()),
                    Err(e) => format!("theme: {}", e),
                };
                self.apply_theme(window, cx);
            }
            Action::SetFont { raw } => {
                self.model.status_line = match self.model.set_font_raw(&raw) {
                    Ok(size) => format!("font size: {:.0}", size),
                    Err(e) => format!("font: {}", e),
                };
                self.apply_theme(window, cx);
            }
            Action::Reload { force } => {
                self.schedule_reload(force);
            }
            Action::SaveUi => self.persist_ui(),
            Action::CopyText(text) => {
                if text.trim().is_empty() {
                    self.model.status_line = "nothing to copy".into();
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.model.status_line = "copied".into();
                }
            }
        }
        let value = self.model.input.clone();
        self.sync_input_state(&value, window, cx);
        self.apply_scroll_offset();
        if self.model.help_open {
            self.apply_help_scroll();
        }
        self.sync_focus(window, cx);
        self.persist_ui();
        cx.notify();
    }

    fn refresh_history_sessions(&mut self, agent_id: &str) {
        match self.engine.list_sessions(agent_id) {
            Ok(list) => self.model.refresh_history(list),
            Err(_) => self.model.refresh_history(Vec::new()),
        }
    }
}
