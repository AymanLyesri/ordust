use super::{messages_to_lines_with_map, Action, GuiState, TranscriptKind, TreeRow};
use crate::gui::model::sessions::agent_history;
use crate::gui::model::shorten;

pub const CONTEXT_MENU_WIDTH: f32 = 190.0;
pub const CONTEXT_MENU_ROW_HEIGHT: f32 = 30.0;
pub const CONTEXT_MENU_HINT_HEIGHT: f32 = 24.0;
pub const CONTEXT_MENU_PAD: f32 = 6.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextItem {
    pub label: String,
    pub enabled: bool,
    pub destructive: bool,
    pub action: Action,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextMenu {
    pub open: bool,
    pub x: f32,
    pub y: f32,
    pub items: Vec<ContextItem>,
    pub selected: usize,
    pub hint: String,
}

impl ContextMenu {
    pub fn height(&self) -> f32 {
        CONTEXT_MENU_PAD * 2.0 + self.items.len() as f32 * CONTEXT_MENU_ROW_HEIGHT + CONTEXT_MENU_HINT_HEIGHT
    }

    pub fn width(&self, window_w: f32) -> f32 {
        CONTEXT_MENU_WIDTH.min((window_w - 8.0).max(40.0))
    }

    pub fn rect(&self, window_w: f32, window_h: f32) -> (f32, f32) {
        let w = self.width(window_w);
        let x = self.x.max(4.0).min((window_w - w - 4.0).max(4.0));
        let y = self.y.max(4.0).min((window_h - self.height() - 4.0).max(4.0));
        (x, y)
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, x: f32, y: f32, items: Vec<ContextItem>, hint: &str) {
        self.open = true;
        self.x = x;
        self.y = y;
        self.selected = items.iter().position(|i| i.enabled).unwrap_or(0);
        self.items = items;
        self.hint = hint.to_string();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.items.clear();
        self.selected = 0;
        self.hint.clear();
    }

    pub fn contains(&self, x: f32, y: f32, window_w: f32, window_h: f32) -> bool {
        if !self.open {
            return false;
        }
        let (left, top) = self.rect(window_w, window_h);
        x >= left && x < left + self.width(window_w) && y >= top && y < top + self.height()
    }

    pub fn hit_test(&self, x: f32, y: f32, window_w: f32, window_h: f32) -> Option<usize> {
        if !self.open {
            return None;
        }
        let (left, top) = self.rect(window_w, window_h);
        if x < left || x >= left + self.width(window_w)
            || y < top + CONTEXT_MENU_PAD
            || y >= top + CONTEXT_MENU_PAD + self.items.len() as f32 * CONTEXT_MENU_ROW_HEIGHT
        {
            return None;
        }
        let index = ((y - top - CONTEXT_MENU_PAD) / CONTEXT_MENU_ROW_HEIGHT) as usize;
        self.items.get(index).filter(|i| i.enabled).map(|_| index)
    }

    pub fn move_selection(&mut self, delta: isize) {
        let enabled: Vec<usize> = self.items.iter().enumerate()
            .filter(|(_, i)| i.enabled).map(|(i, _)| i).collect();
        if enabled.is_empty() {
            self.selected = 0;
            return;
        }
        let pos = enabled.iter().position(|&i| i == self.selected).unwrap_or(0);
        let next = (pos as isize + delta).rem_euclid(enabled.len() as isize) as usize;
        self.selected = enabled[next];
    }

    pub fn choose(&mut self, index: usize) -> Option<Action> {
        if !self.open {
            return None;
        }
        let action = self.items.get(index).filter(|i| i.enabled).map(|i| i.action.clone());
        self.close();
        action
    }

    pub fn enter(&mut self) -> Option<Action> {
        let selected = self.selected;
        self.choose(selected)
    }

    pub fn escape(&mut self) -> bool {
        if self.open {
            self.close();
            true
        } else {
            false
        }
    }

    pub fn click_outside(&mut self, x: f32, y: f32, window_w: f32, window_h: f32) -> bool {
        if self.open && !self.contains(x, y, window_w, window_h) {
            self.close();
            true
        } else {
            false
        }
    }
}

pub(crate) fn message_label(message: &crate::Message) -> String {
    match message.role.as_str() {
        "tool" => format!("tool {}", message.name.as_deref().unwrap_or("result")),
        "assistant" => format!("assistant: {}", shorten(
            message.content.as_deref().filter(|s| !s.is_empty()).unwrap_or("tool call"), 48)),
        "user" => format!("user: {}", shorten(message.content.as_deref().unwrap_or(""), 48)),
        other => other.to_string(),
    }
}

impl GuiState {
    pub fn open_workspace_context_menu(&mut self, row_index: usize, x: f32, y: f32) -> bool {
        let Some(TreeRow::Workspace { workspace, .. }) = self.rows.get(row_index).cloned() else {
            return false;
        };
        self.selected = row_index;
        self.context_menu.open(
            x,
            y,
            vec![ContextItem {
                label: "Delete".into(),
                enabled: true,
                destructive: true,
                action: Action::WorkspaceDelete { workspace_id: workspace.id },
            }],
            "↑↓ select · Enter · Esc",
        );
        true
    }

    pub fn transcript_message_index(&self, agent_id: &str, line_index: usize) -> Option<usize> {
        let line = self.transcripts.get(agent_id)?.get(line_index)?;
        if matches!(line.kind, TranscriptKind::Notice | TranscriptKind::Error) {
            return None;
        }
        let agent = self.state.agents.iter().find(|a| a.id == agent_id)?;
        let history = agent_history(&self.state_dir, agent);
        let (rendered, indices) = messages_to_lines_with_map(&history);
        if let Some(candidate) = rendered.get(line_index) {
            if candidate.kind == line.kind && candidate.text == line.text {
                return indices[line_index];
            }
        }
        if let Some(pos) = rendered.iter().position(|l| l.kind == line.kind && l.text == line.text) {
            return indices[pos];
        }
        if line.kind == TranscriptKind::Assistant {
            if let Some(pos) = rendered.iter().position(|l| l.kind == TranscriptKind::Assistant
                && (l.text.starts_with(&line.text) || line.text.starts_with(&l.text)))
            {
                return indices[pos];
            }
        }
        None
    }

    pub fn open_transcript_context_menu(&mut self, line_index: usize, x: f32, y: f32) -> bool {
        let Some(agent_id) = self.selected_agent().map(|a| a.id.clone()) else {
            return false;
        };
        let line_text = self.transcripts.get(&agent_id)
            .and_then(|lines| lines.get(line_index))
            .map(|line| line.text.clone())
            .unwrap_or_default();
        let index = self.transcript_message_index(&agent_id, line_index);
        let hint = if index.is_some() {
            "↑↓ select · Enter · Esc"
        } else {
            "no message to revert here"
        };
        self.context_menu.open(
            x,
            y,
            vec![
                ContextItem {
                    label: "Copy".into(),
                    enabled: !line_text.trim().is_empty(),
                    destructive: false,
                    action: Action::CopyText(line_text),
                },
                ContextItem {
                    label: "Revert".into(),
                    enabled: index.is_some(),
                    destructive: true,
                    action: Action::RevertBefore { agent_id, message_index: index.unwrap_or(0) },
                },
            ],
            hint,
        );
        true
    }

    pub fn open_agent_context_menu(&mut self, row_index: usize, x: f32, y: f32) -> bool {
        let Some(TreeRow::Agent { agent, has_children, .. }) = self.rows.get(row_index).cloned() else {
            return false;
        };
        let hint = if has_children {
            "also closes children · Esc"
        } else {
            "removes row · Esc"
        };
        self.context_menu.open(
            x,
            y,
            vec![ContextItem {
                label: "Close agent".into(),
                enabled: true,
                destructive: true,
                action: Action::Remove { agent_id: agent.id },
            }],
            hint,
        );
        true
    }

    pub fn close_context_menu(&mut self) {
        self.context_menu.close();
    }
}
