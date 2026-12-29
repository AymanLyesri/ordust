use super::{Action, GuiState, TranscriptKind};

pub const TOOL_PREVIEW_LINES: usize = 4;
pub const TOOL_PREVIEW_CHARS: usize = 240;

pub fn is_destructive_command(tool: &str, summary: &str) -> bool {
    if tool != "bash" {
        return false;
    }
    let lower = summary.to_ascii_lowercase();
    let patterns = [
        "rm -rf", "rm -fr", "rm -f", "sudo ", "mkfs", "dd if=", "git reset --hard",
        "git push --force", "git push -f", "chmod -r", "chown -r", "pkill", "kill -9",
        "> /dev/", "| sh", "| bash", "truncate ", "shred ",
    ];
    patterns.iter().any(|pattern| lower.contains(pattern))
}

pub fn tool_preview(text: &str, expanded: bool) -> (String, bool) {
    if expanded {
        return (text.to_string(), false);
    }
    let lines: Vec<&str> = text.lines().collect();
    let too_many = lines.len() > TOOL_PREVIEW_LINES;
    let too_long = text.chars().count() > TOOL_PREVIEW_CHARS;
    if !too_many && !too_long {
        return (text.to_string(), false);
    }
    let mut preview = if too_many {
        lines[..TOOL_PREVIEW_LINES].join("\n")
    } else {
        text.to_string()
    };
    if preview.chars().count() > TOOL_PREVIEW_CHARS {
        preview = preview.chars().take(TOOL_PREVIEW_CHARS).collect();
    }
    let marker = if too_many {
        format!("\n… {} more lines", lines.len() - TOOL_PREVIEW_LINES)
    } else {
        "\n… truncated preview".to_string()
    };
    (format!("{}{}", preview, marker), true)
}

pub fn tool_needs_toggle(text: &str) -> bool {
    tool_preview(text, false).1
}

pub fn line_needs_toggle(lines: &[super::TranscriptLine], index: usize) -> bool {
    lines.get(index)
        .filter(|line| matches!(line.kind, TranscriptKind::ToolCall | TranscriptKind::ToolResult | TranscriptKind::Diff(_)))
        .is_some_and(|line| tool_needs_toggle(&line.text))
}

impl GuiState {
    pub fn is_tool_expanded(&self, index: usize) -> bool {
        self.expanded_lines.contains(&index)
    }

    pub fn line_needs_toggle(&self, index: usize) -> bool {
        self.active_lines().is_some_and(|lines| line_needs_toggle(lines, index))
    }

    pub fn toggle_line_expand(&mut self, index: usize) -> bool {
        if !self.active_lines().is_some_and(|lines| line_needs_toggle(lines, index)) {
            return false;
        }
        if !self.expanded_lines.remove(&index) {
            self.expanded_lines.insert(index);
        }
        true
    }

    pub fn toggle_tool_expand(&mut self, index: usize) {
        if !self.expanded_lines.remove(&index) {
            self.expanded_lines.insert(index);
        }
    }

    pub fn collapse_all_tools(&mut self) {
        self.expanded_lines.clear();
    }

    pub fn approval_decision(&self, allow: bool) -> Action {
        match self.selected_agent().filter(|a| a.pending_approval.is_some()) {
            Some(agent) => Action::Approve { agent_id: agent.id.clone(), allow },
            None => Action::Redraw,
        }
    }

    pub fn answer_button(&mut self) -> Action {
        let text = self.answer_input.trim().to_string();
        self.answer_text(&text)
    }

    pub fn answer_text(&mut self, text: &str) -> Action {
        let Some(agent) = self.selected_agent().filter(|a| a.pending_question.is_some()).cloned() else {
            return Action::Redraw;
        };
        let text = text.trim().to_string();
        if text.is_empty() {
            self.status_line = format!("type a custom answer to {} or pick an option", agent.name);
            Action::Redraw
        } else {
            Action::Reply { agent_id: agent.id, text }
        }
    }

    pub fn answer_option(&mut self, option: &str) -> Action {
        let Some(agent) = self.selected_agent().filter(|a| a.pending_question.is_some()).cloned() else {
            return Action::Redraw;
        };
        if !agent.pending_options.iter().any(|o| o == option) {
            return Action::Redraw;
        }
        Action::Reply { agent_id: agent.id, text: option.to_string() }
    }

    pub fn copy_drag_selection(&mut self) -> String {
        let text = self.copied_text();
        self.selection = None;
        if !text.is_empty() {
            self.status_line = "copied".into();
        }
        text
    }

    pub fn tool_line_text(&self, index: usize) -> Option<String> {
        self.active_lines()?.get(index)
            .filter(|line| matches!(line.kind, TranscriptKind::ToolCall | TranscriptKind::ToolResult | TranscriptKind::Diff(_)))
            .map(|line| line.text.clone())
    }
}
