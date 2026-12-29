use super::tree::hit_test;
use super::{Action, ClickTarget, Focus, GuiState, LayoutGeometry, TreeRow};

pub const SLASH_ROW_HEIGHT: f32 = 26.0;
pub const SLASH_WIDTH: f32 = 420.0;
pub const SLASH_LEFT: f32 = 16.0;
pub const SLASH_PAD: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: &'static str,
    pub description: &'static str,
    pub takes_arg: bool,
}

pub const SLASH_COMMANDS: &[SlashCommand] = &[
    SlashCommand { name: "/new", description: "start a fresh session (alias /clear)", takes_arg: false },
    SlashCommand { name: "/clear", description: "alias for /new", takes_arg: false },
    SlashCommand { name: "/compact", description: "compact conversation history into a summary", takes_arg: false },
    SlashCommand { name: "/model", description: "/model opens model picker, /model <name> overrides, default clears", takes_arg: true },
    SlashCommand { name: "/profile", description: "/profile shows profile + source paths, /profile <name> sets it", takes_arg: true },
    SlashCommand { name: "/export", description: "export transcript to markdown", takes_arg: false },
    SlashCommand { name: "/verify", description: "verify selected workspace (cached)", takes_arg: false },
    SlashCommand { name: "/land", description: "/land [message] verifies and commits workspace", takes_arg: true },
    SlashCommand { name: "/theme", description: "/theme [dark|light] switches theme, empty toggles", takes_arg: true },
    SlashCommand { name: "/font", description: "/font [size|+|-|reset] sets root font size", takes_arg: true },
    SlashCommand { name: "/reload", description: "/reload [now|force] schedules GUI re-exec when idle, now forces", takes_arg: true },
    SlashCommand { name: "/help", description: "list slash commands and key help", takes_arg: false },
];

pub fn hit_test_slash(
    x: f32,
    y: f32,
    g: &LayoutGeometry,
    rows: &[TreeRow],
    slash_count: usize,
) -> ClickTarget {
    if slash_count > 0 {
        let left = g.sidebar_width + super::CARD_MARGIN + 1.0 + SLASH_LEFT;
        let top = g.input_top - slash_count as f32 * SLASH_ROW_HEIGHT - SLASH_PAD * 2.0;
        if x >= left && x < left + SLASH_WIDTH && y >= top && y < g.input_top {
            let idx = ((y - top - SLASH_PAD).max(0.0) / SLASH_ROW_HEIGHT).floor() as usize;
            return ClickTarget::SlashItem(idx.min(slash_count - 1));
        }
    }
    hit_test(x, y, g, rows)
}

impl GuiState {
    pub fn slash_eligible(&self) -> bool {
        self.focus == Focus::Input
            && self.prompt_dir.is_none()
            && self.prompt_workspace.is_none()
            && self.prompt_rename.is_none()
            && self.prompt_ws_rename.is_none()
            && !self.prompt_worktree
            && self.prompt_acceptance_cmd.is_none()
            && self.prompt_land.is_none()
            && !self.search_open
            && !self.history_open
            && self.confirm_workspace_remove.is_none()
            && !self.selected_agent().is_some_and(|a| a.pending_approval.is_some())
            && !self.model_picker_open
    }

    pub fn slash_query(&self) -> Option<&str> {
        let rest = self.input.strip_prefix('/')?;
        if rest.contains(char::is_whitespace) {
            None
        } else {
            Some(rest)
        }
    }

    pub fn slash_items(&self) -> Vec<&'static SlashCommand> {
        let Some(query) = self.slash_query() else {
            return Vec::new();
        };
        let q = query.to_ascii_lowercase();
        SLASH_COMMANDS.iter()
            .filter(|c| {
                let name = c.name.trim_start_matches('/').to_ascii_lowercase();
                name.starts_with(&q) || c.name.to_ascii_lowercase().starts_with(&q)
            })
            .collect()
    }

    pub fn slash_popover_visible(&self) -> bool {
        self.slash_open && self.slash_eligible() && !self.slash_items().is_empty()
    }

    pub fn refresh_slash(&mut self) {
        let eligible = self.slash_eligible();
        let query_ok = self.input.starts_with('/') && !self.input.contains(char::is_whitespace);
        self.slash_open = eligible && query_ok;
        self.slash_selected = 0;
    }

    pub fn close_slash(&mut self) {
        self.slash_open = false;
        self.slash_selected = 0;
    }

    pub fn selected_slash(&self) -> Option<&'static SlashCommand> {
        let items = self.slash_items();
        if items.is_empty() {
            return None;
        }
        items.get(self.slash_selected.min(items.len() - 1)).copied()
    }

    pub fn move_slash_selection(&mut self, delta: isize) {
        let len = self.slash_items().len();
        if len == 0 {
            return;
        }
        let next = (self.slash_selected as isize + delta).rem_euclid(len as isize);
        self.slash_selected = next as usize;
    }

    pub fn accept_slash(&mut self) {
        let Some(cmd) = self.selected_slash() else {
            return;
        };
        if cmd.takes_arg {
            self.input = format!("{} ", cmd.name);
        } else {
            self.input = cmd.name.to_string();
        }
        self.close_slash();
    }

    pub fn slash_enter(&mut self) -> Action {
        let trimmed = self.input.trim().to_string();
        let exact = SLASH_COMMANDS.iter().any(|c| c.name == trimmed);
        if exact {
            self.close_slash();
            return self.slash_command(&trimmed);
        }
        let Some(cmd) = self.selected_slash() else {
            self.close_slash();
            return Action::Redraw;
        };
        self.close_slash();
        if cmd.takes_arg {
            self.input = format!("{} ", cmd.name);
            return Action::Redraw;
        }
        self.input = cmd.name.to_string();
        self.slash_command(cmd.name)
    }

    pub fn click_slash_item(&mut self, index: usize) -> Action {
        if !self.slash_popover_visible() {
            return Action::Redraw;
        }
        let items = self.slash_items();
        let Some(cmd) = items.get(index).copied() else {
            return Action::Redraw;
        };
        self.slash_selected = index;
        if cmd.takes_arg {
            self.input = format!("{} ", cmd.name);
            self.close_slash();
            self.focus = Focus::Input;
            return Action::Redraw;
        }
        self.close_slash();
        self.input = cmd.name.to_string();
        self.slash_command(cmd.name)
    }
}
