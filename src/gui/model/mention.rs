use super::{Action, Focus, GuiState, LayoutGeometry};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionItem {
    File(String),
    Agent { label: String },
}

pub const MENTION_LIMIT: usize = 8;
pub const MENTION_ROW_HEIGHT: f32 = 26.0;

pub fn collect_mention_files(root: &Path) -> Vec<String> {
    let mut out = BTreeSet::new();
    walk(root, root, 0, &mut out);
    out.into_iter().collect()
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut BTreeSet<String>) {
    if depth > 3 || out.len() >= 400 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if out.len() >= 400 {
            return;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, depth + 1, out);
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            out.insert(rel);
        }
    }
}

impl GuiState {
    pub fn free_input(&self) -> bool {
        self.prompt_dir.is_none()
            && self.prompt_workspace.is_none()
            && self.prompt_rename.is_none()
            && self.prompt_ws_rename.is_none()
            && !self.prompt_worktree
            && self.prompt_acceptance_cmd.is_none()
            && self.prompt_land.is_none()
            && !self.search_open
            && !self.history_open
            && !self.model_picker_open
            && self.confirm_workspace_remove.is_none()
    }

    pub fn mention_token(&self) -> Option<(usize, String)> {
        if !self.free_input() || self.focus != Focus::Input {
            return None;
        }
        let text = &self.input;
        if text.starts_with('/') {
            return None;
        }
        let at = text.rfind('@')?;
        let before_ok = at == 0 || text[..at].chars().last().is_some_and(|c| c.is_whitespace());
        if !before_ok {
            return None;
        }
        let query = &text[at + 1..];
        if query.contains(char::is_whitespace) {
            return None;
        }
        Some((at, query.to_string()))
    }

    pub fn refresh_mention(&mut self) {
        if self.mention_token().is_some() {
            if !self.mention_open {
                let ws = self.selected_workspace();
                let cwd = ws.and_then(|id| {
                    self.state.workspaces.iter().find(|w| w.id == id).map(|w| PathBuf::from(&w.path))
                });
                self.mention_files = cwd.map(|c| collect_mention_files(&c)).unwrap_or_default();
                self.mention_open = true;
            }
            self.mention_selected = 0;
        } else {
            self.close_mention();
        }
    }

    pub fn close_mention(&mut self) {
        self.mention_open = false;
        self.mention_selected = 0;
    }

    pub fn mention_items(&self) -> Vec<MentionItem> {
        if !self.mention_open {
            return Vec::new();
        }
        let Some((_, query)) = self.mention_token() else { return Vec::new() };
        let ql = query.to_ascii_lowercase();
        let mut items = Vec::new();
        if let Some(ws) = self.selected_workspace() {
            for agent in self.state.agents.iter().filter(|a| a.workspace == ws) {
                let matches = ql.is_empty()
                    || agent.name.to_ascii_lowercase().contains(&ql);
                if matches {
                    items.push(MentionItem::Agent { label: agent.name.clone() });
                }
            }
        }
        for file in &self.mention_files {
            if ql.is_empty() || file.to_ascii_lowercase().contains(&ql) {
                items.push(MentionItem::File(file.clone()));
            }
        }
        items.truncate(MENTION_LIMIT);
        items
    }

    pub fn mention_popover_visible(&self) -> bool {
        self.mention_open && self.mention_token().is_some() && !self.mention_items().is_empty()
    }

    pub fn mention_label(item: &MentionItem) -> String {
        match item {
            MentionItem::File(path) => path.clone(),
            MentionItem::Agent { label } => format!("agent: {}", label),
        }
    }

    pub fn move_mention_selection(&mut self, delta: isize) {
        let len = self.mention_items().len();
        if len == 0 {
            return;
        }
        let next = (self.mention_selected as isize + delta).rem_euclid(len as isize);
        self.mention_selected = next as usize;
    }

    pub fn accept_mention(&mut self) -> Action {
        let Some((at, _)) = self.mention_token() else {
            self.close_mention();
            return Action::Redraw;
        };
        let items = self.mention_items();
        let Some(item) = items.get(self.mention_selected.min(items.len().saturating_sub(1))).cloned() else {
            self.close_mention();
            return Action::Redraw;
        };
        let completion = match item {
            MentionItem::File(path) => path,
            MentionItem::Agent { label } => label,
        };
        let mut next = self.input[..at].to_string();
        next.push('@');
        next.push_str(&completion);
        next.push(' ');
        self.input = next;
        self.close_mention();
        self.refresh_slash();
        Action::Redraw
    }

    pub fn mention_row_at(&self, x: f32, y: f32, g: &LayoutGeometry) -> Option<usize> {
        if !self.mention_popover_visible() {
            return None;
        }
        let count = self.mention_items().len();
        let left = g.sidebar_width + super::CARD_MARGIN + 1.0 + super::SLASH_LEFT;
        let top = g.input_top - count as f32 * MENTION_ROW_HEIGHT - super::SLASH_PAD * 2.0;
        if x < left || x >= left + super::SLASH_WIDTH || y < top || y >= g.input_top {
            return None;
        }
        let row = ((y - top - super::SLASH_PAD) / MENTION_ROW_HEIGHT).floor() as isize;
        if row < 0 || row as usize >= count {
            return None;
        }
        Some(row as usize)
    }

    pub fn click_mention(&mut self, index: usize) -> Action {
        let len = self.mention_items().len();
        if index >= len {
            return Action::Redraw;
        }
        self.mention_selected = index;
        self.accept_mention()
    }
}
