use super::{Action, Focus, GuiState, InputAction, TreeRow};
use crate::Workspace;
use std::path::PathBuf;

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

    pub fn start_workspace_remove(&mut self) -> Action {
        let Some(ws) = self.selected_workspace_row() else { return Action::Redraw };
        self.confirm_workspace_remove = Some(ws.id);
        self.input.clear();
        self.focus = Focus::Sidebar;
        self.status_line = format!("Remove workspace {}? y/n", ws.name);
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
        Some(format!("Remove workspace {}? y/n", name))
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

    pub fn pick_workspace_path(&mut self, path: PathBuf) -> Option<InputAction> {
        self.cancel_input();
        Some(InputAction::NewWorkspace { path })
    }

    pub fn remove_workspace_from_view(&mut self, workspace_id: &str) {
        let ids: Vec<String> = self.state.agents.iter()
            .filter(|a| a.workspace == workspace_id).map(|a| a.id.clone()).collect();
        for id in ids {
            self.remove_from_view(&id);
        }
        self.state.workspaces.retain(|w| w.id != workspace_id);
        self.rebuild_rows();
        while matches!(self.rows.get(self.selected), Some(TreeRow::Gap) | None) && !self.rows.is_empty() {
            self.selected = self.selected.saturating_sub(1);
        }
        self.follow_output();
    }
}
