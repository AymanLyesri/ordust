use super::{GuiState, TranscriptLine};

pub const TRANSCRIPT_LINE_HEIGHT: f32 = 22.0;
pub const TRANSCRIPT_OVERSCAN: usize = 8;

pub fn wheel_scroll_lines(dy: f32) -> isize {
    (-dy / 20.0).round() as isize
}

pub fn visible_window(total: usize, scroll: usize, viewport_lines: usize, overscan: usize) -> (usize, usize) {
    let viewport = viewport_lines.max(1);
    let top = scroll.min(total).saturating_sub(viewport).min(total.saturating_sub(viewport));
    let start = top.saturating_sub(overscan);
    let end = (top + viewport + overscan).min(total);
    (start, end)
}

impl GuiState {
    pub fn transcript_window(&self, viewport_lines: usize) -> (usize, Vec<TranscriptLine>) {
        let lines = self.active_lines().unwrap_or(&[]);
        let (start, end) = visible_window(lines.len(), self.scroll, viewport_lines, TRANSCRIPT_OVERSCAN);
        (start, lines[start..end].to_vec())
    }

    pub fn visible_line_at_y(&self, y: f32, line_height: f32, viewport_lines: usize) -> Option<usize> {
        let lines = self.active_lines().unwrap_or(&[]);
        let (start, end) = visible_window(lines.len(), self.scroll, viewport_lines, TRANSCRIPT_OVERSCAN);
        if start >= end || line_height <= 0.0 {
            return None;
        }
        let offset = ((y.max(0.0) / line_height).floor() as usize).min(end - start - 1);
        Some(start + offset)
    }
}
