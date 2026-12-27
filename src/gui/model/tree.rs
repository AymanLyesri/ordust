use super::{ClickTarget, LayoutGeometry};
use crate::{Agent, State, VerifyResult, Workspace};
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub const MAX_TREE_TEXT: usize = 80;
pub const WORKSPACE_REMOVE_WIDTH: f32 = 24.0;
pub const WORKSPACE_REMOVE_RIGHT: f32 = 12.0;
pub const HEADER_BUTTON_LEFT: f32 = 24.0;
pub const HEADER_BUTTON_WIDTH: f32 = 76.0;
pub const HEADER_BUTTON_GAP: f32 = 8.0;
pub const HEADER_STOP_TREE_WIDTH: f32 = 96.0;

#[derive(Clone, Debug)]
pub enum TreeRow {
    Workspace { workspace: Workspace, collapsed: bool, agent_count: usize },
    Agent { agent: Agent, depth: usize, title_prefix: String, detail: String },
    Gap,
}

pub fn status_glyph(status: &str) -> &'static str {
    match status {
        "working" => "●",
        "idle" => "○",
        "done" => "✓",
        "error" => "✗",
        "blocked" => "?",
        _ => "◌",
    }
}

pub fn needs_attention(status: &str) -> Option<&'static str> {
    match status {
        "error" => Some("error"),
        "blocked" => Some("needs you"),
        _ => None,
    }
}

pub fn verify_badge(verify: Option<&VerifyResult>) -> (&'static str, &'static str) {
    match verify {
        None => ("—", "muted"),
        Some(v) => match v.status.as_str() {
            "running" => ("⟳", "working"),
            "passed" => if v.cached { ("✓ cached", "done") } else { ("✓", "done") },
            "failed" => ("✗", "error"),
            _ => ("—", "muted"),
        },
    }
}

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn worktree_label(cwd: &str) -> String {
    let path = cwd.trim_end_matches('/');
    if path.is_empty() {
        return "/".into();
    }
    if Some(path) == env::var_os("HOME").as_deref().and_then(|h| h.to_str()) {
        return "~".into();
    }
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path).into()
}

pub fn git_branch(cwd: &str) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    if let Some(hit) = cache.get(cwd) {
        return hit.clone();
    }
    let branch = Command::new("git")
        .args(["-C", cwd, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty() && s != "HEAD");
    cache.insert(cwd.to_string(), branch.clone());
    branch
}

fn worktree_text(cwd: &str) -> String {
    let mut text = worktree_label(cwd);
    if let Some(branch) = git_branch(cwd) {
        text.push_str(" · ");
        text.push_str(&branch);
    }
    cap_chars(&text, MAX_TREE_TEXT)
}

fn title_prefix(depth: usize, ancestors: &[bool], glyph: &str, is_last: bool) -> String {
    if depth == 0 {
        return format!("{} ", glyph);
    }
    let mut prefix = vec![' '; 4 * depth];
    for (i, non_last) in ancestors.iter().enumerate() {
        if *non_last {
            prefix[4 * (i + 1) + 2] = '│';
        }
    }
    let conn = if is_last { '└' } else { '├' };
    format!("{}{} {}─ ", prefix.into_iter().collect::<String>(), glyph, conn)
}

fn detail_prefix(depth: usize, ancestors: &[bool], is_last: bool, has_children: bool) -> String {
    let mut prefix = vec![' '; 6 + 4 * depth];
    for (i, non_last) in ancestors.iter().enumerate() {
        if *non_last {
            prefix[4 * (i + 1)] = '│';
        }
    }
    if depth >= 1 && !is_last {
        prefix[4 * depth] = '│';
    }
    if has_children {
        prefix[4 * depth + 4] = '│';
    }
    prefix.into_iter().collect()
}

fn sort_key(a: &Agent, index: usize) -> (usize, usize, String, u64, usize) {
    let status_rank = match a.status.as_str() {
        "error" | "blocked" => 0,
        "working" => 1,
        "done" => 2,
        "idle" => 3,
        _ => 4,
    };
    let role_rank = a.name.split_once('-')
        .map(|(p, _)| match p.to_ascii_lowercase().as_str() {
            "foreman" => 0,
            "planner" => 1,
            "worker" => 2,
            "reviewer" => 3,
            "scout" => 4,
            _ => 5,
        })
        .unwrap_or(5);
    (status_rank, role_rank, a.name.to_lowercase(), a.created, index)
}

struct Emitted<'a> {
    agent: &'a Agent,
    depth: usize,
    ancestors: Vec<bool>,
    is_last: bool,
    has_children: bool,
}

fn emit<'a>(
    agent: &'a Agent,
    depth: usize,
    ancestors: Vec<bool>,
    is_last: bool,
    by_parent: &HashMap<Option<&'a str>, Vec<(usize, &'a Agent)>>,
    seen: &mut HashSet<&'a str>,
    out: &mut Vec<Emitted<'a>>,
) -> usize {
    if !seen.insert(agent.id.as_str()) {
        return 0;
    }
    let pos = out.len();
    out.push(Emitted { agent, depth, ancestors: ancestors.clone(), is_last, has_children: false });
    let kids = by_parent.get(&Some(agent.id.as_str())).cloned().unwrap_or_default();
    let mut child_ancestors = ancestors;
    if depth >= 1 {
        child_ancestors.push(!is_last);
    }
    let mut emitted = 0;
    let last = kids.len().saturating_sub(1);
    for (i, (_, kid)) in kids.iter().enumerate() {
        emitted += emit(kid, depth + 1, child_ancestors.clone(), i == last, by_parent, seen, out);
    }
    out[pos].has_children = emitted > 0;
    1 + emitted
}

pub fn format_tree_row(row: &TreeRow, queued: usize) -> String {
    match row {
        TreeRow::Workspace { workspace, collapsed, agent_count } => {
            format!("{} {} ({})", if *collapsed { "▸" } else { "▾" }, workspace.name, agent_count)
        }
        TreeRow::Agent { agent, title_prefix, .. } => {
            let mut text = format!("{}{}", title_prefix, cap_chars(&agent.name, MAX_TREE_TEXT));
            if queued > 0 {
                text.push_str(&format!("  {} queued", queued));
            }
            if let Some(badge) = needs_attention(&agent.status) {
                text.push_str(&format!("  {}", badge));
            }
            if agent.pending_approval.is_some() {
                text.push_str("  approval");
            }
            text
        }
        TreeRow::Gap => String::new(),
    }
}

pub fn tree_detail_line(row: &TreeRow) -> Option<String> {
    match row {
        TreeRow::Agent { detail, .. } => Some(detail.clone()),
        _ => None,
    }
}

pub fn tree_rows(state: &State, collapsed: &HashSet<String>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for (w_idx, ws) in state.workspaces.iter().enumerate() {
        if w_idx > 0 {
            rows.push(TreeRow::Gap);
        }
        let is_collapsed = collapsed.contains(&ws.id);
        let agent_count = state.agents.iter().filter(|a| a.workspace == ws.id).count();
        rows.push(TreeRow::Workspace { workspace: ws.clone(), collapsed: is_collapsed, agent_count });
        if is_collapsed {
            continue;
        }
        let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate()
            .filter(|(_, a)| a.workspace == ws.id)
            .collect();
        indexed.sort_by_key(|(i, a)| sort_key(a, *i));
        let ids: HashSet<&str> = indexed.iter().map(|(_, a)| a.id.as_str()).collect();
        let mut by_parent: HashMap<Option<&str>, Vec<(usize, &Agent)>> = HashMap::new();
        for (i, a) in &indexed {
            let parent = a.parent_id.as_deref().filter(|p| ids.contains(*p));
            by_parent.entry(parent).or_default().push((*i, a));
        }
        let roots = by_parent.get(&None).cloned().unwrap_or_default();
        let mut seen = HashSet::new();
        let mut emitted = Vec::new();
        let last = roots.len().saturating_sub(1);
        for (i, (_, root)) in roots.iter().enumerate() {
            emit(root, 0, Vec::new(), i == last, &by_parent, &mut seen, &mut emitted);
        }
        for node in emitted {
            let glyph = status_glyph(&node.agent.status);
            let title_prefix = title_prefix(node.depth, &node.ancestors, glyph, node.is_last);
            let prefix = detail_prefix(node.depth, &node.ancestors, node.is_last, node.has_children);
            let detail_text = worktree_text(&node.agent.cwd);
            rows.push(TreeRow::Agent {
                agent: node.agent.clone(),
                depth: node.depth,
                title_prefix,
                detail: format!("{}{}", prefix, cap_chars(&detail_text, MAX_TREE_TEXT)),
            });
        }
    }
    rows
}

pub fn hit_test(x: f32, y: f32, g: &LayoutGeometry, rows: &[TreeRow]) -> ClickTarget {
    if x < g.sidebar_width {
        if y < g.header_height {
            return ClickTarget::NewWorkspaceButton;
        }
        if y >= g.footer_top && y < g.footer_top + super::STATUS_HEIGHT {
            let button = |left: f32| x >= left && x < left + super::prefs::FOOTER_BUTTON_WIDTH;
            if button(super::prefs::FOOTER_THEME_LEFT) {
                return ClickTarget::ThemeButton;
            }
            if button(super::prefs::FOOTER_SMALLER_LEFT) {
                return ClickTarget::FontSmallerButton;
            }
            if button(super::prefs::FOOTER_LARGER_LEFT) {
                return ClickTarget::FontLargerButton;
            }
            return ClickTarget::None;
        }
        let mut top = g.header_height;
        for (idx, row) in rows.iter().enumerate() {
            if idx >= g.row_count {
                break;
            }
            let h = match row {
                TreeRow::Agent { .. } => super::AGENT_ROW_HEIGHT,
                _ => g.row_height,
            };
            if y >= top && y < top + h {
                if x < g.arrow_width && matches!(row, TreeRow::Workspace { .. }) {
                    return ClickTarget::ToggleCollapse(idx);
                }
                if matches!(row, TreeRow::Workspace { .. })
                    && x >= g.sidebar_width - WORKSPACE_REMOVE_RIGHT - WORKSPACE_REMOVE_WIDTH
                    && x < g.sidebar_width - WORKSPACE_REMOVE_RIGHT
                {
                    return ClickTarget::WorkspaceRemoveButton(idx);
                }
                return if matches!(row, TreeRow::Gap) {
                    ClickTarget::None
                } else {
                    ClickTarget::SidebarRow(idx)
                };
            }
            top += h;
        }
        return ClickTarget::None;
    }
    if y >= super::CARD_MARGIN && y < super::CARD_MARGIN + super::CARD_HEADER_HEIGHT {
        let left = g.sidebar_width + HEADER_BUTTON_LEFT;
        let gap = HEADER_BUTTON_GAP;
        let w = HEADER_BUTTON_WIDTH;
        if x >= left && x < left + w {
            return ClickTarget::CancelButton;
        }
        if x >= left + w + gap && x < left + 2.0 * w + gap {
            return ClickTarget::SpawnChildButton;
        }
        let tree_left = left + 2.0 * (w + gap);
        if x >= tree_left && x < tree_left + HEADER_STOP_TREE_WIDTH {
            return ClickTarget::CancelSubtreeButton;
        }
    }
    if y >= g.input_top && y < g.footer_top {
        ClickTarget::Input
    } else {
        ClickTarget::Content
    }
}
