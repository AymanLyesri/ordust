use super::{Action, Focus, GuiState, InputAction, TreeRow};
use crate::Workspace;
use std::path::PathBuf;
use std::process::Command;

pub(super) fn today() -> String {
    Command::new("date").args(["+%Y-%m-%d"]).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

impl GuiState {
    pub fn selected_workspace_row(&self) -> Option<Workspace> {
        match self.rows.get(self.selected) {
            Some(TreeRow::Workspace { workspace, .. }) => Some(workspace.clone()),
            _ => None,
        }
    }

    pub fn start_workspace_rename(&mut self) -> Action {
        let Some(ws) = self.selected_workspace_row() else { return Action::Redraw };
        self.prompt_ws_rename = Some(ws.id);
        self.input = ws.name;
        self.focus = Focus::Input;
        self.status_line = "rename workspace: enter new name".into();
        Action::Redraw
    }

    pub fn handle_workspace_rename_enter(&mut self) -> Option<Action> {
        let id = self.prompt_ws_rename.take()?;
        let name = self.input.trim().to_string();
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line.clear();
        if name.is_empty() {
            None
        } else {
            Some(Action::RenameWorkspace { workspace_id: id, name })
        }
    }

    pub fn workspace_active_agents(&self, workspace_id: &str) -> usize {
        self.state.agents.iter()
            .filter(|a| a.workspace == workspace_id && matches!(a.status.as_str(), "working" | "blocked"))
            .count()
    }

    pub fn start_workspace_remove(&mut self) -> Action {
        let Some(ws) = self.selected_workspace_row() else { return Action::Redraw };
        self.start_workspace_remove_for(&ws.id)
    }

    pub fn start_workspace_remove_for(&mut self, workspace_id: &str) -> Action {
        let Some(ws) = self.state.workspaces.iter().find(|w| w.id == workspace_id).cloned() else {
            return Action::Redraw;
        };
        if let Some(i) = self.rows.iter().position(|r| matches!(r,
            TreeRow::Workspace { workspace, .. } if workspace.id == workspace_id))
        {
            self.selected = i;
        }
        self.confirm_workspace_remove = Some(ws.id);
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line = self.workspace_remove_prompt().unwrap_or_else(|| format!("Remove workspace {}? y/n", ws.name));
        Action::Redraw
    }

    pub fn resolve_workspace_remove(&mut self, allow: bool) -> Option<Action> {
        let id = self.confirm_workspace_remove.take()?;
        self.status_line.clear();
        if allow {
            Some(Action::RemoveWorkspace { workspace_id: id })
        } else {
            None
        }
    }

    pub fn workspace_remove_prompt(&self) -> Option<String> {
        let id = self.confirm_workspace_remove.as_deref()?;
        let name = self.state.workspaces.iter().find(|w| w.id == id).map(|w| w.name.as_str()).unwrap_or(id);
        let active = self.workspace_active_agents(id);
        if active > 0 {
            Some(format!("Remove workspace {} and {} active agent(s)? y/n", name, active))
        } else {
            Some(format!("Remove workspace {}? y/n", name))
        }
    }

    pub fn start_worktree(&mut self) -> Action {
        self.prompt_worktree = true;
        self.input.clear();
        self.focus = Focus::Input;
        self.status_line = "worktree: enter <repo-path> <branch>".into();
        Action::Redraw
    }

    pub fn handle_worktree_enter(&mut self) -> Option<Action> {
        if !self.prompt_worktree {
            return None;
        }
        let mut parts = self.input.trim().split_whitespace();
        let parsed = (parts.next().map(str::to_string), parts.next().map(str::to_string));
        match (&parsed.0, &parsed.1) {
            (Some(repo), Some(branch)) => {
                let (repo, branch) = (repo.clone(), branch.clone());
                self.prompt_worktree = false;
                self.input.clear();
                self.focus = Focus::Sidebar;
                self.status_line.clear();
                Some(Action::WorktreeWorkspace { repo: repo.into(), branch: branch.into() })
            }
            _ => {
                self.status_line = "worktree: enter <repo-path> <branch>".into();
                None
            }
        }
    }

    pub fn start_acceptance_cmd(&mut self) -> Action {
        let Some(ws_id) = self.selected_workspace() else { return Action::Redraw };
        let current = self.state.workspaces.iter().find(|w| w.id == ws_id)
            .and_then(|w| w.acceptance_cmd.clone()).unwrap_or_default();
        self.prompt_acceptance_cmd = Some(ws_id);
        self.input = current;
        self.focus = Focus::Input;
        self.status_line = "acceptance command: enter command (empty clears)".into();
        Action::Redraw
    }

    pub fn handle_acceptance_cmd_enter(&mut self) -> Option<Action> {
        let id = self.prompt_acceptance_cmd.take()?;
        let cmd = self.input.trim().to_string();
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line.clear();
        Some(Action::SetAcceptanceCmd { workspace_id: id, cmd })
    }

    pub fn start_land(&mut self) -> Action {
        let Some(ws_id) = self.selected_workspace() else { return Action::Redraw };
        self.prompt_land = Some(ws_id);
        self.input = format!("ordust: land {}", today());
        self.focus = Focus::Input;
        self.status_line = "land: enter commit message (runs fresh verify + commit)".into();
        Action::Redraw
    }

    pub fn handle_land_enter(&mut self) -> Option<Action> {
        let id = self.prompt_land.take()?;
        let message = self.input.trim().to_string();
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line.clear();
        if message.is_empty() {
            None
        } else {
            Some(Action::LandWorkspace { workspace_id: id, message })
        }
    }

    pub fn pick_workspace_path(&mut self, path: PathBuf) -> Option<InputAction> {
        self.cancel_input();
        Some(InputAction::NewWorkspace { path })
    }

    pub fn drop_paths(&mut self, paths: &[PathBuf]) -> Vec<Action> {
        let actions: Vec<Action> = paths.iter()
            .filter(|p| p.is_dir())
            .map(|p| Action::NewWorkspace { path: p.clone() })
            .collect();
        if actions.is_empty() {
            self.status_line = "drop a folder to add a workspace".into();
        }
        actions
    }

    pub fn arm_workspace_remove(&mut self, row_index: usize) -> Action {
        let Some(TreeRow::Workspace { workspace, .. }) = self.rows.get(row_index).cloned() else {
            return Action::None;
        };
        if self.armed_workspace_remove.as_deref() == Some(workspace.id.as_str()) {
            self.armed_workspace_remove = None;
            self.status_line.clear();
            if self.workspace_active_agents(&workspace.id) > 0 {
                self.confirm_workspace_remove = Some(workspace.id);
                self.status_line = self.workspace_remove_prompt().unwrap_or_default();
                return Action::Redraw;
            }
            Action::RemoveWorkspace { workspace_id: workspace.id }
        } else {
            self.armed_workspace_remove = Some(workspace.id.clone());
            self.status_line = format!("click − again to remove workspace {}", workspace.name);
            Action::Redraw
        }
    }

    pub fn remove_workspace_from_view(&mut self, workspace_id: &str) {
        if self.armed_workspace_remove.as_deref() == Some(workspace_id) {
            self.armed_workspace_remove = None;
        }
        let ids: Vec<String> = self.state.agents.iter()
            .filter(|a| a.workspace == workspace_id).map(|a| a.id.clone()).collect();
        for id in ids {
            self.remove_from_view(&id);
        }
        self.state.workspaces.retain(|w| w.id != workspace_id);
        if self.confirm_workspace_remove.as_deref() == Some(workspace_id) {
            self.confirm_workspace_remove = None;
        }
        self.rebuild_rows();
        while matches!(self.rows.get(self.selected), Some(TreeRow::Gap) | None) && !self.rows.is_empty() {
            self.selected = self.selected.saturating_sub(1);
        }
        self.follow_output();
    }
}
