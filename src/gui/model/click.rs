use super::{Action, GuiState, TreeRow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Input,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
    SidebarRow(usize),
    ToggleCollapse(usize),
    WorkspaceRemoveButton(usize),
    NewWorkspaceButton,
    CancelButton,
    SpawnChildButton,
    CancelSubtreeButton,
    SlashItem(usize),
    ThemeButton,
    FontSmallerButton,
    FontLargerButton,
    Input,
    Content,
    None,
}



pub(super) fn click_target(view: &mut GuiState, target: ClickTarget) -> Action {
    if !matches!(target, ClickTarget::WorkspaceRemoveButton(_)) {
        view.disarm_workspace_remove();
    }
    if target != ClickTarget::None {
        view.clear_selection();
    }
    match target {
        ClickTarget::WorkspaceRemoveButton(index) => view.arm_workspace_remove(index),
        ClickTarget::ToggleCollapse(index) => {
            if let Some(TreeRow::Workspace { workspace, .. }) = view.rows.get(index).cloned() {
                view.toggle_collapse(&workspace.id);
                return Action::Redraw;
            }
            Action::None
        }
        ClickTarget::SidebarRow(index) => {
            let old_agent = view.selected_agent().map(|a| a.id.clone());
            if let Some(row) = view.rows.get(index).cloned() {
                match row {
                    TreeRow::Gap => return Action::None,
                    TreeRow::Workspace { workspace, collapsed, .. } => {
                        if !collapsed {
                            if let Some(i) = view.rows.iter().position(|r| matches!(r,
                                TreeRow::Agent { agent, .. } if agent.workspace == workspace.id)) {
                                view.selected = i;
                            } else {
                                view.selected = index;
                            }
                        } else {
                            view.selected = index;
                        }
                    }
                    TreeRow::Agent { .. } => view.selected = index,
                }
                view.switch_selected_agent(old_agent);
                view.follow_output();
                view.sync_ui_prefs();
                view.focus = Focus::Sidebar;
                return Action::Redraw;
            }
            Action::None
        }
        ClickTarget::CancelButton => {
            if let Some(agent) = view.selected_agent().filter(|a| a.status == "working" || a.status == "blocked") {
                Action::Cancel { agent_id: agent.id.clone() }
            } else {
                Action::Redraw
            }
        }
        ClickTarget::SpawnChildButton => view.start_spawn_child(),
        ClickTarget::CancelSubtreeButton => view.selected_agent()
            .map(|a| Action::CancelSubtree { agent_id: a.id.clone() })
            .unwrap_or(Action::Redraw),
        ClickTarget::NewWorkspaceButton => Action::PickFolder,
        ClickTarget::SlashItem(index) => view.click_slash_item(index),
        ClickTarget::ThemeButton => Action::SetTheme { raw: "toggle".into() },
        ClickTarget::FontSmallerButton => Action::SetFont { raw: "-".into() },
        ClickTarget::FontLargerButton => Action::SetFont { raw: "+".into() },
        ClickTarget::Input => {
            view.focus = Focus::Input;
            Action::Redraw
        }
        ClickTarget::Content => {
            view.focus = Focus::Sidebar;
            Action::Redraw
        }
        ClickTarget::None => Action::None,
    }
}
