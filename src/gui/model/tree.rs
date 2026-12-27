use super::{ClickTarget, LayoutGeometry};
use crate::{Agent, State, Workspace};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub enum TreeRow {
    Workspace { workspace: Workspace, collapsed: bool, agent_count: usize },
    Agent { agent: Agent, depth: usize },
}

pub fn status_glyph(status: &str) -> &'static str {
    match status {
        "working" => "⟳",
        "done" => "✓",
        "error" => "✗",
        "idle" => "○",
        _ => "·",
    }
}

pub fn needs_attention(status: &str) -> Option<&'static str> {
    match status {
        "error" => Some("error"),
        "idle" => Some("needs you"),
        _ => None,
    }
}

pub fn format_tree_row(row: &TreeRow, queued: usize) -> String {
    match row {
        TreeRow::Workspace { workspace, collapsed, agent_count } => {
            format!("{} {} ({})", if *collapsed { "▸" } else { "▾" }, workspace.name, agent_count)
        }
        TreeRow::Agent { agent, depth } => {
            let mut text = format!("{}{} {}", "  ".repeat(depth + 1), status_glyph(&agent.status), agent.name);
            if queued > 0 {
                text.push_str(&format!("  {} queued", queued));
            }
            if let Some(badge) = needs_attention(&agent.status) {
                text.push_str(&format!("  {}", badge));
            }
            text
        }
    }
}

pub fn tree_rows(state: &State, collapsed: &HashSet<String>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for ws in &state.workspaces {
        let is_collapsed = collapsed.contains(&ws.id);
        let agent_count = state.agents.iter().filter(|a| a.workspace == ws.id).count();
        rows.push(TreeRow::Workspace { workspace: ws.clone(), collapsed: is_collapsed, agent_count });
        if is_collapsed {
            continue;
        }
        let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate()
            .filter(|(_, a)| a.workspace == ws.id)
            .collect();
        indexed.sort_by_key(|(i, a)| (a.created, *i));
        fn visit(parent: Option<&str>, depth: usize, agents: &[(usize, &Agent)], rows: &mut Vec<TreeRow>) {
            for (_, a) in agents.iter().filter(|(_, a)| a.parent_id.as_deref() == parent) {
                rows.push(TreeRow::Agent { agent: (*a).clone(), depth });
                visit(Some(&a.id), depth + 1, agents, rows);
            }
        }
        visit(None, 0, &indexed, &mut rows);
    }
    rows
}

pub fn hit_test(x: f32, y: f32, g: &LayoutGeometry, rows: &[TreeRow]) -> ClickTarget {
    if x < g.sidebar_width {
        if y < g.header_height {
            return ClickTarget::NewWorkspaceButton;
        }
        let idx = ((y - g.header_height) / g.row_height).floor() as isize;
        if idx >= 0 && (idx as usize) < g.row_count {
            let idx = idx as usize;
            if x < g.arrow_width && matches!(rows.get(idx), Some(TreeRow::Workspace { .. })) {
                return ClickTarget::ToggleCollapse(idx);
            }
            return ClickTarget::SidebarRow(idx);
        }
        return ClickTarget::None;
    }
    if y >= g.input_top && y < g.footer_top {
        ClickTarget::Input
    } else {
        ClickTarget::Content
    }
}
