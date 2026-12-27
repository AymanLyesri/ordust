use super::{Action, Focus, GuiState, KeyInput};
use std::env;
use std::path::PathBuf;

pub(super) fn handle_key(view: &mut GuiState, input: KeyInput) -> Action {
    let KeyInput { key, control, alt, shift, .. } = input;
    if control && !alt {
        match key.as_str() {
            "c" => return Action::Copy,
            "d" => return Action::Quit,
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
        return match key.as_str() {
            "escape" => { view.close_history(); Action::Redraw }
            "up" | "k" => { view.move_history(-1); Action::Redraw }
            "down" | "j" => { view.move_history(1); Action::Redraw }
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
    if !control && !alt && view.prompt_dir.is_none() && view.prompt_workspace.is_none() {
        if let Some(a) = view.selected_agent().filter(|a| a.pending_approval.is_some()) {
            match key.as_str() {
                "y" => return Action::Approve { agent_id: a.id.clone(), allow: true },
                "n" => return Action::Approve { agent_id: a.id.clone(), allow: false },
                _ => {}
            }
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
            if view.focus == Focus::Input || view.prompt_dir.is_some()
                || view.prompt_workspace.is_some() || view.prompt_rename.is_some() {
                view.cancel_input();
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
                None => Action::Redraw,
            };
        }
        _ => {}
    }
    if view.focus == Focus::Sidebar && !control && !alt && view.prompt_dir.is_none() && view.prompt_workspace.is_none() {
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
            "h" => view.selected_agent()
                .map(|a| Action::OpenHistory { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "e" => view.selected_agent()
                .map(|a| Action::Export { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "r" => view.start_rename(),
            _ => Action::None,
        }
    } else if view.focus == Focus::Input && !control && !alt {
        match key.as_str() {
            "backspace" => {
                view.input.pop();
                Action::Redraw
            }
            _ if key.chars().count() == 1 => {
                view.input.push_str(&key);
                Action::Redraw
            }
            _ => Action::None,
        }
    } else {
        Action::None
    }
}
