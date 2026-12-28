use super::{tree_row_top, Action, GuiState, TreeRow, AGENT_MENU_RIGHT, HEADER_HEIGHT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Input,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
    SidebarRow(usize),
    ToggleCollapse(usize),
    WorkspaceAddAgentButton(usize),
    AgentMenu(usize),
    NewWorkspaceButton,
    SlashItem(usize),
    ThemeButton,
    FontSmallerButton,
    FontLargerButton,
    InspectButton,
    Input,
    Content,
    None,
}



pub(super) fn click_target(view: &mut GuiState, target: ClickTarget) -> Action {
    if target != ClickTarget::None {
        view.clear_selection();
    }
    match target {
        ClickTarget::WorkspaceAddAgentButton(index) => match view.rows.get(index).cloned() {
            Some(TreeRow::Workspace { workspace, .. }) => Action::AddAgent { workspace_id: workspace.id },
            _ => Action::None,
        },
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
        ClickTarget::NewWorkspaceButton => Action::PickFolder,
        ClickTarget::SlashItem(index) => view.click_slash_item(index),
        ClickTarget::ThemeButton => Action::SetTheme { raw: "toggle".into() },
        ClickTarget::FontSmallerButton => Action::SetFont { raw: "-".into() },
        ClickTarget::FontLargerButton => Action::SetFont { raw: "+".into() },
        ClickTarget::InspectButton => Action::ToggleInspect,
        ClickTarget::Input => {
            view.focus = Focus::Input;
            Action::Redraw
        }
        ClickTarget::Content => {
            view.focus = Focus::Sidebar;
            Action::Redraw
        }
        ClickTarget::AgentMenu(index) => {
            let x = view.sidebar_width - AGENT_MENU_RIGHT - 4.0;
            let y = tree_row_top(&view.rows, index, HEADER_HEIGHT) + 4.0;
            if view.open_agent_context_menu(index, x, y) {
                return Action::Redraw;
            }
            Action::None
        }
        ClickTarget::None => Action::None,
    }
}
