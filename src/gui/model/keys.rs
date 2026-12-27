use super::{Action, Focus, GuiState, KeyInput};
use std::env;
use std::path::PathBuf;

pub(super) fn handle_key(view: &mut GuiState, input: KeyInput) -> Action {
    view.disarm_workspace_remove();
    if view.context_menu.is_open() {
        return match input.key.as_str() {
            "up" => { view.context_menu.move_selection(-1); Action::Redraw }
            "down" | "tab" => { view.context_menu.move_selection(1); Action::Redraw }
            "enter" => view.context_menu.enter().unwrap_or(Action::Redraw),
            "escape" => { view.context_menu.close(); Action::Redraw }
            _ => Action::None,
        };
    }
    let KeyInput { key, control, alt, shift, .. } = input;
    if control && !alt && key == "k" {
        if view.palette_open {
            view.close_palette();
        } else {
            view.open_palette();
        }
        return Action::Redraw;
    }
    if view.palette_open {
        return match key.as_str() {
            "escape" => { view.close_palette(); Action::Redraw }
            "up" => { view.palette_move(-1); Action::Redraw }
            "down" => { view.palette_move(1); Action::Redraw }
            "enter" => view.palette_execute_selected(),
            "backspace" => { view.palette_backspace(); Action::Redraw }
            _ if !control && !alt && key.chars().count() == 1 => { view.palette_push(&key); Action::Redraw }
            _ => Action::None,
        };
    }
    if view.help_open {
        if key == "f1" {
            view.close_help();
            return Action::Redraw;
        }
        return match key.as_str() {
            "escape" | "?" => { view.close_help(); Action::Redraw }
            "up" => { view.scroll_help(-1); Action::Redraw }
            "down" => { view.scroll_help(1); Action::Redraw }
            "pageup" => { view.scroll_help(-5); Action::Redraw }
            "pagedown" => { view.scroll_help(5); Action::Redraw }
            _ => Action::None,
        };
    }
    if key == "f1" {
        view.open_help();
        return Action::Redraw;
    }
    if control && !alt {
        match key.as_str() {
            "c" => return Action::Copy,
            "d" => return Action::Quit,
            "=" | "+" => return Action::SetFont { raw: "+".into() },
            "-" => return Action::SetFont { raw: "-".into() },
            "0" => return Action::SetFont { raw: "reset".into() },
            "f" => {
                view.open_search();
                return Action::Redraw;
            }
            "n" if view.focus == Focus::Sidebar && !view.history_open && !view.search_open => {
                return view.selected_agent()
                    .map(|a| Action::NewSession { agent_id: a.id.clone() })
                    .unwrap_or(Action::None);
            }
            _ => {}
        }
    }
    if view.history_open {
        if view.history_rename.is_some() {
            return match key.as_str() {
                "escape" => { view.cancel_history_rename(); Action::Redraw }
                "enter" => view.handle_history_rename_enter(),
                "backspace" => { view.history_rename_backspace(); Action::Redraw }
                _ if !control && !alt && key.chars().count() == 1 => {
                    view.history_rename_push(&key);
                    Action::Redraw
                }
                _ => Action::None,
            };
        }
        if view.history_search {
            return match key.as_str() {
                "escape" | "enter" => { view.close_history_search(); Action::Redraw }
                "backspace" => { view.history_query_backspace(); Action::Redraw }
                _ if !control && !alt && key.chars().count() == 1 => {
                    view.history_query_push(&key);
                    Action::Redraw
                }
                _ => Action::None,
            };
        }
        return match key.as_str() {
            "escape" => { view.close_history(); Action::Redraw }
            "up" | "k" => { view.move_history(-1); Action::Redraw }
            "down" | "j" => { view.move_history(1); Action::Redraw }
            "/" => { view.start_history_search(); Action::Redraw }
            "d" => match view.history_selected_file() {
                Some(file) => view.selected_agent().map(|a| a.id.clone())
                    .map(|agent_id| Action::DeleteSession { agent_id, file })
                    .unwrap_or(Action::Redraw),
                None => Action::Redraw,
            },
            "r" => view.start_history_rename(),
            "e" => match view.history_selected_file() {
                Some(file) => view.selected_agent().map(|a| a.id.clone())
                    .map(|agent_id| Action::ExportSession { agent_id, file })
                    .unwrap_or(Action::Redraw),
                None => Action::Redraw,
            },
            "enter" => match view.history_selected_file() {
                Some(file) => {
                    let id = view.selected_agent().map(|a| a.id.clone());
                    view.close_history();
                    id.map(|agent_id| Action::UseSession { agent_id, file })
                        .unwrap_or(Action::Redraw)
                }
                None => Action::Redraw,
            },
            _ => Action::None,
        };
    }
    if view.search_open {
        return match key.as_str() {
            "escape" => { view.close_search(); Action::Redraw }
            "enter" => { view.next_search_match(if shift { -1 } else { 1 }); Action::Redraw }
            "n" => { view.next_search_match(1); Action::Redraw }
            "p" => { view.next_search_match(-1); Action::Redraw }
            "backspace" => {
                let mut q = view.search_query.clone();
                q.pop();
                view.set_search_query(q);
                Action::Redraw
            }
            _ if !control && !alt && key.chars().count() == 1 => {
                let mut q = view.search_query.clone();
                q.push_str(&key);
                view.set_search_query(q);
                Action::Redraw
            }
            _ => Action::None,
        };
    }
    if view.confirm_workspace_remove.is_some() {
        return match key.as_str() {
            "y" | "Y" => view.resolve_workspace_remove(true).unwrap_or(Action::Redraw),
            "n" | "N" | "escape" => {
                let _ = view.resolve_workspace_remove(false);
                Action::Redraw
            }
            "enter" => match view.input.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => view.resolve_workspace_remove(true).unwrap_or(Action::Redraw),
                "n" | "no" => {
                    let _ = view.resolve_workspace_remove(false);
                    Action::Redraw
                }
                _ => Action::Redraw,
            },
            _ => Action::Redraw,
        };
    }
    let any_prompt = view.prompt_dir.is_some() || view.prompt_workspace.is_some()
        || view.prompt_spawn_child.is_some()
        || view.prompt_rename.is_some() || view.prompt_ws_rename.is_some() || view.prompt_worktree
        || view.prompt_acceptance_cmd.is_some() || view.prompt_land.is_some();
    if !control && !alt && !any_prompt {
        if let Some(a) = view.selected_agent().filter(|a| a.pending_approval.is_some()) {
            match key.as_str() {
                "y" => return Action::Approve { agent_id: a.id.clone(), allow: true },
                "n" => return Action::Approve { agent_id: a.id.clone(), allow: false },
                _ => {}
            }
        }
    }
    if view.model_picker_open {
        match key.as_str() {
            "escape" => {
                view.close_model_picker();
                return Action::Redraw;
            }
            "up" => {
                view.move_model_picker(-1);
                return Action::Redraw;
            }
            "down" => {
                view.move_model_picker(1);
                return Action::Redraw;
            }
            "enter" => return view.model_picker_choose_selected(),
            "backspace" => {
                view.model_picker_backspace();
                return Action::Redraw;
            }
            _ if !control && !alt && key.chars().count() == 1 => {
                view.model_picker_push(&key);
                return Action::Redraw;
            }
            _ => return Action::None,
        }
    }
    if view.mention_popover_visible() && !control && !alt {
        match key.as_str() {
            "up" => { view.move_mention_selection(-1); return Action::Redraw; }
            "down" => { view.move_mention_selection(1); return Action::Redraw; }
            "tab" | "enter" => return view.accept_mention(),
            "escape" => { view.close_mention(); return Action::Redraw; }
            _ => {}
        }
    }
    if view.slash_popover_visible() && !control && !alt {
        match key.as_str() {
            "up" => {
                view.move_slash_selection(-1);
                return Action::Redraw;
            }
            "down" => {
                view.move_slash_selection(1);
                return Action::Redraw;
            }
            "tab" => {
                view.accept_slash();
                return Action::Redraw;
            }
            "escape" => {
                view.close_slash();
                return Action::Redraw;
            }
            "enter" => return view.slash_enter(),
            _ => {}
        }
    }
    match key.as_str() {
        "tab" => {
            view.toggle_focus();
            return Action::Redraw;
        }
        "pageup" => {
            view.scroll_transcript(-5);
            return Action::Redraw;
        }
        "pagedown" => {
            view.scroll_transcript(5);
            return Action::Redraw;
        }
        "escape" => {
            if view.focus == Focus::Input || any_prompt {
                view.cancel_input();
                view.close_slash();
                return Action::Redraw;
            }
            return view.selected_agent()
                .filter(|a| a.status == "working" || a.status == "blocked")
                .map(|a| Action::Cancel { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw);
        }
        "enter" => {
            if view.prompt_rename.is_some() {
                return view.handle_rename_enter().unwrap_or(Action::Redraw);
            }
            if view.prompt_ws_rename.is_some() {
                return view.handle_workspace_rename_enter().unwrap_or(Action::Redraw);
            }
            if view.prompt_worktree {
                return view.handle_worktree_enter().unwrap_or(Action::Redraw);
            }
            if view.prompt_acceptance_cmd.is_some() {
                return view.handle_acceptance_cmd_enter().unwrap_or(Action::Redraw);
            }
            if view.prompt_land.is_some() {
                return view.handle_land_enter().unwrap_or(Action::Redraw);
            }
            if let Some(ws_id) = view.prompt_workspace.take() {
                let prompt = view.input.trim().to_string();
                view.input.clear();
                view.focus = Focus::Sidebar;
                view.status_line.clear();
                return Action::SetWorkspacePrompt { workspace_id: ws_id, prompt };
            }
            return match view.handle_input_enter() {
                Some(super::InputAction::Submit { agent_id, prompt }) => Action::Submit { agent_id, prompt },
                Some(super::InputAction::Reply { agent_id, text }) => Action::Reply { agent_id, text },
                Some(super::InputAction::Approve { agent_id, allow }) => Action::Approve { agent_id, allow },
                Some(super::InputAction::NewWorkspace { path }) => Action::NewWorkspace { path },
                Some(super::InputAction::SpawnChild { parent_id, name }) => Action::SpawnChild { parent_id, name },
                Some(super::InputAction::Slash(action)) => action,
                None => Action::Redraw,
            };
        }
        _ => {}
    }
    if view.focus == Focus::Sidebar && !control && !alt && !any_prompt {
        match key.as_str() {
            "up" | "k" => {
                view.move_selection(-1);
                Action::Redraw
            }
            "down" | "j" => {
                view.move_selection(1);
                Action::Redraw
            }
            "left" => {
                if let Some(ws) = view.selected_workspace() {
                    view.collapse_workspace(&ws);
                }
                Action::Redraw
            }
            "right" => {
                if let Some(ws) = view.selected_workspace() {
                    view.expand_workspace(&ws);
                }
                Action::Redraw
            }
            "q" => Action::Quit,
            "t" => Action::SetTheme { raw: "toggle".into() },
            "n" => view.start_spawn_child(),
            "S" => view.selected_agent()
                .map(|a| Action::CancelSubtree { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "x" => view.selected_agent()
                .map(|a| Action::Remove { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "w" => {
                let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                view.start_new_workspace(&cwd);
                Action::Redraw
            }
            "s" => view.start_workspace_prompt(),
            "c" => view.selected_agent()
                .filter(|a| a.status == "idle" || a.status == "done")
                .map(|a| Action::Compact { agent_id: a.id.clone() })
                .unwrap_or(Action::None),
            "/" => { view.open_search(); Action::Redraw }
            "?" => { view.open_help(); Action::Redraw }
            "h" => view.selected_agent()
                .map(|a| Action::OpenHistory { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "e" => view.selected_agent()
                .map(|a| Action::Export { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "r" => view.start_rename(),
            "m" => view.start_workspace_rename(),
            "X" => view.start_workspace_remove(),
            "g" => view.start_worktree(),
            "o" => view.selected_workspace_row()
                .map(|w| Action::OpenEditor { workspace_id: w.id })
                .unwrap_or(Action::Redraw),
            "A" => view.start_acceptance_cmd(),
            "v" => view.selected_workspace()
                .map(|id| Action::VerifyWorkspace { workspace_id: id })
                .unwrap_or(Action::Redraw),
            "l" => view.start_land(),
            _ => Action::None,
        }
    } else if view.focus == Focus::Input && control && !alt && matches!(key.as_str(), "up" | "down") {
        if key == "up" { view.history_prev(); } else { view.history_next(); }
        Action::Redraw
    } else if view.focus == Focus::Input && !control && !alt {
        match key.as_str() {
            "up" => { view.history_prev(); Action::Redraw }
            "down" => { view.history_next(); Action::Redraw }
            "backspace" => {
                view.input.pop();
                view.refresh_slash();
                view.refresh_mention();
                Action::Redraw
            }
            _ if key.chars().count() == 1 => {
                view.input.push_str(&key);
                view.refresh_slash();
                view.refresh_mention();
                Action::Redraw
            }
            _ => Action::None,
        }
    } else {
        Action::None
    }
}
