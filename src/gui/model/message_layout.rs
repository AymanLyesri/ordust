use super::{tool_preview, TranscriptKind, TranscriptLine};

pub const USER_BUBBLE_MAX_WIDTH: f32 = 640.0;
pub const BOTTOM_TOLERANCE_PX: f32 = 2.0;
pub const PAGE_SCROLL_RATIO: f32 = 0.8;

pub fn is_right_aligned(kind: TranscriptKind) -> bool {
    kind == TranscriptKind::User
}

pub fn message_prefix(kind: TranscriptKind) -> &'static str {
    match kind {
        TranscriptKind::User => "",
        TranscriptKind::Assistant => "",
        TranscriptKind::Thinking => "thinking ",
        TranscriptKind::ToolCall => "",
        TranscriptKind::ToolOutput => "output ",
        TranscriptKind::ToolResult => "result ",
        TranscriptKind::Notice => "notice ",
        TranscriptKind::Error => "error ",
        TranscriptKind::Diff(_) => "",
    }
}

pub fn line_at_y(bounds: &[(f32, f32)], y: f32) -> Option<usize> {
    bounds.iter().position(|&(top, bottom)| y >= top && y < bottom)
}

pub fn transcript_line_bounds<F: Fn(usize) -> bool>(
    lines: &[TranscriptLine],
    width: f32,
    top: f32,
    line_height: f32,
    expanded: F,
) -> Vec<(f32, f32)> {
    let per_row = (((width - 40.0).max(80.0)) / 7.5).floor() as usize;
    let mut cursor = top;
    lines.iter().enumerate().map(|(i, line)| {
        let is_tool = matches!(line.kind, TranscriptKind::ToolCall | TranscriptKind::ToolResult);
        let display = if is_tool {
            tool_preview(&line.text, expanded(i)).0
        } else {
            line.text.clone()
        };
        let text = if is_right_aligned(line.kind) {
            display
        } else {
            format!("{}{}", message_prefix(line.kind), display)
        };
        let rows = text.split('\n')
            .map(|part| (part.chars().count() + per_row - 1) / per_row)
            .sum::<usize>().max(1);
        let height = rows as f32 * line_height + 10.0;
        let bounds = (cursor, cursor + height);
        cursor += height;
        bounds
    }).collect()
}

pub fn clamp_scroll_px(offset: f32, max_offset: f32) -> f32 {
    offset.clamp(-max_offset.max(0.0), 0.0)
}

pub fn scroll_after_delta(offset: f32, max_offset: f32, delta: f32) -> f32 {
    clamp_scroll_px(offset + delta, max_offset)
}

pub fn scroll_by_pixels(offset: f32, max_offset: f32, delta: f32) -> f32 {
    scroll_after_delta(offset, max_offset, delta)
}

pub fn at_bottom(offset: f32, max_offset: f32) -> bool {
    -offset >= max_offset - BOTTOM_TOLERANCE_PX
}

pub fn follow_after_scroll(auto_follow: bool, offset: f32, max_offset: f32) -> bool {
    auto_follow && at_bottom(offset, max_offset)
}

pub fn page_scroll_delta(viewport_px: f32, down: bool) -> f32 {
    let step = -(viewport_px * PAGE_SCROLL_RATIO).max(20.0);
    if down { step } else { -step }
}
