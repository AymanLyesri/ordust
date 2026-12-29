use super::{GuiState, TranscriptKind};

impl GuiState {
    pub fn start_selection(&mut self, line: usize) {
        self.selection = Some((line, line));
    }

    pub fn extend_selection(&mut self, line: usize) {
        match self.selection {
            Some((start, _)) => self.selection = Some((start, line)),
            None => self.selection = Some((line, line)),
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    pub fn copy_line(&mut self, line: usize) -> String {
        self.selection = Some((line, line));
        self.copied_text()
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection.map(|(a, b)| (a.min(b), a.max(b)))
    }

    pub fn copied_text(&self) -> String {
        let lines = self.active_lines().unwrap_or(&[]);
        match self.selection_range() {
            Some((start, end)) if !lines.is_empty() => {
                let start = start.min(lines.len() - 1);
                let end = end.min(lines.len() - 1);
                lines[start..=end].iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
            }
            _ => lines.iter().rev().find(|l| l.kind == TranscriptKind::Assistant)
                .map(|l| l.text.clone()).unwrap_or_default(),
        }
    }

    pub fn line_at_y(&self, y: f32, line_height: f32) -> Option<usize> {
        let len = self.transcript_len();
        if len == 0 || line_height <= 0.0 {
            return None;
        }
        Some(((y.max(0.0) / line_height).floor() as usize).min(len - 1))
    }
}
