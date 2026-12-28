use super::{AGENT_MENU_RIGHT, AGENT_MENU_WIDTH, ClickTarget, LayoutGeometry};
use crate::{Agent, State, VerifyResult, Workspace};
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub const MAX_TREE_TEXT: usize = 80;
pub const WORKSPACE_REMOVE_WIDTH: f32 = 24.0;
pub const WORKSPACE_REMOVE_RIGHT: f32 = 12.0;
pub const WAITING_GLYPH: &str = "\u{f04b2}";
pub const NERD_MONO_FONT: &str = "JetBrainsMono Nerd Font Mono";

#[derive(Clone, Debug)]
pub enum TreeRow {
    Workspace { workspace: Workspace, collapsed: bool, agent_count: usize },
    Agent {
        agent: Agent,
        depth: usize,
        detail: String,
        glyph: &'static str,
        waiting: Option<String>,
        has_children: bool,
    },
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

fn sort_key(a: &Agent, index: usize, has_children: bool, waiting: bool) -> (usize, usize, usize, usize, String, u64, usize) {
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
            "researcher" => 2,
            "worker" => 3,
            "reviewer" => 4,
            "scout" => 5,
            _ => 6,
        })
        .unwrap_or(6);
    (usize::from(!waiting), usize::from(!has_children), status_rank, role_rank, a.name.to_lowercase(), a.created, index)
}

fn is_descendant(state: &State, candidate: &Agent, ancestor_id: &str) -> bool {
    let mut current = candidate.parent_id.as_deref();
    let mut seen = HashSet::new();
    while let Some(pid) = current {
        if pid == ancestor_id {
            return true;
        }
        if !seen.insert(pid) {
            return false;
        }
        current = state.agents.iter().find(|a| a.id == pid).and_then(|a| a.parent_id.as_deref());
    }
    false
}

pub fn waiting_descendants(state: &State, agent: &Agent) -> usize {
    state.agents.iter()
        .filter(|a| a.id != agent.id && is_descendant(state, a, &agent.id))
        .filter(|a| matches!(a.status.as_str(), "working" | "blocked"))
        .count()
}

struct Emitted<'a> {
    agent: &'a Agent,
    depth: usize,
    workspace: &'a str,
    has_children: bool,
}

fn emit<'a>(
    agent: &'a Agent,
    depth: usize,
    workspace: &'a str,
    by_parent: &HashMap<Option<&'a str>, Vec<(usize, &'a Agent)>>,
    seen: &mut HashSet<&'a str>,
    out: &mut Vec<Emitted<'a>>,
) -> usize {
    if !seen.insert(agent.id.as_str()) {
        return 0;
    }
    let pos = out.len();
    out.push(Emitted { agent, depth, workspace, has_children: false });
    let kids = by_parent.get(&Some(agent.id.as_str())).cloned().unwrap_or_default();
    let mut emitted = 0;
    for (_, kid) in kids.iter() {
        emitted += emit(kid, depth + 1, workspace, by_parent, seen, out);
    }
    out[pos].has_children = emitted > 0;
    1 + emitted
}

pub fn tree_waiting_text(row: &TreeRow) -> Option<&str> {
    match row {
        TreeRow::Agent { waiting, .. } => waiting.as_deref(),
        _ => None,
    }
}

pub fn tree_row_top(rows: &[TreeRow], idx: usize, top: f32) -> f32 {
    top + rows.iter().take(idx).map(|r| match r {
        TreeRow::Agent { .. } => super::AGENT_ROW_HEIGHT,
        _ => super::ROW_HEIGHT,
    }).sum::<f32>()
}

pub fn format_tree_row(row: &TreeRow, queued: usize) -> String {
    match row {
        TreeRow::Workspace { workspace, collapsed, agent_count } => {
            format!("{} {} ({})", if *collapsed { "▸" } else { "▾" }, workspace.name, agent_count)
        }
        TreeRow::Agent { agent, glyph, .. } => {
            let mut text = format!("{} {}", glyph, cap_chars(&agent.name, MAX_TREE_TEXT));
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
    let ids: HashSet<&str> = state.agents.iter().map(|a| a.id.as_str()).collect();
    let parents: HashSet<&str> = state.agents.iter()
        .filter_map(|a| a.parent_id.as_deref().filter(|p| ids.contains(*p)))
        .collect();
    let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate().collect();
    indexed.sort_by_key(|(i, a)| sort_key(
        a, *i, parents.contains(a.id.as_str()),
        !matches!(a.status.as_str(), "error" | "blocked") && waiting_descendants(state, a) > 0,
    ));
    let mut by_parent: HashMap<Option<&str>, Vec<(usize, &Agent)>> = HashMap::new();
    for (i, a) in &indexed {
        let parent = a.parent_id.as_deref().filter(|p| ids.contains(*p));
        by_parent.entry(parent).or_default().push((*i, a));
    }
    let mut seen = HashSet::new();
    let mut emitted = Vec::new();
    let roots = by_parent.get(&None).cloned().unwrap_or_default();
    for (_, root) in roots.iter() {
        emit(root, 0, root.workspace.as_str(), &by_parent, &mut seen, &mut emitted);
    }
    for (_, a) in &indexed {
        if !seen.contains(a.id.as_str()) {
            emit(a, 0, a.workspace.as_str(), &by_parent, &mut seen, &mut emitted);
        }
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for node in &emitted {
        let n = counts.get(node.workspace).copied().unwrap_or(0) + 1;
        counts.insert(node.workspace, n);
    }
    let mut rows = Vec::new();
    for (w_idx, ws) in state.workspaces.iter().enumerate() {
        if w_idx > 0 {
            rows.push(TreeRow::Gap);
        }
        let is_collapsed = collapsed.contains(&ws.id);
        let agent_count = counts.get(ws.id.as_str()).copied().unwrap_or(0);
        rows.push(TreeRow::Workspace { workspace: ws.clone(), collapsed: is_collapsed, agent_count });
        if is_collapsed {
            continue;
        }
        for node in emitted.iter().filter(|n| n.workspace == ws.id) {
            let active = waiting_descendants(state, node.agent);
            let waiting = if !node.has_children {
                None
            } else if active > 0 {
                Some(format!("waiting on {} {}", active, if active == 1 { "child" } else { "children" }))
            } else {
                let n = by_parent.get(&Some(node.agent.id.as_str())).map(|v| v.len()).unwrap_or(0);
                Some(format!("{} {}", n, if n == 1 { "child" } else { "children" }))
            };
            let glyph = if active > 0 && !matches!(node.agent.status.as_str(), "error" | "blocked") {
                WAITING_GLYPH
            } else {
                status_glyph(&node.agent.status)
            };
            rows.push(TreeRow::Agent {
                agent: node.agent.clone(),
                depth: node.depth,
                detail: worktree_text(&node.agent.cwd),
                glyph,
                waiting,
                has_children: node.has_children,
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
            return super::prefs::footer_target(x);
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
                if matches!(row, TreeRow::Agent { .. })
                    && x >= g.sidebar_width - AGENT_MENU_RIGHT - AGENT_MENU_WIDTH
                    && x < g.sidebar_width - AGENT_MENU_RIGHT
                {
                    return ClickTarget::AgentMenu(idx);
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
    if y >= g.input_top && y < g.footer_top {
        ClickTarget::Input
    } else {
        ClickTarget::Content
    }
}
