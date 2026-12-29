use super::{tool_preview, TranscriptKind, TranscriptLine};

pub const USER_BUBBLE_MAX_WIDTH: f32 = 640.0;
pub const BOTTOM_TOLERANCE_PX: f32 = 2.0;
pub const PAGE_SCROLL_RATIO: f32 = 0.8;
pub const TRANSCRIPT_ROW_ESTIMATE: f32 = 22.0;
pub const TRANSCRIPT_ROW_GAP: f32 = 8.0;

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
        let rows = if is_right_aligned(line.kind) {
            display.split('\n')
                .map(|part| (part.chars().count() + per_row - 1) / per_row)
                .sum::<usize>()
        } else {
            let prefix = message_prefix(line.kind);
            std::iter::once(prefix.chars().count() + display.lines().next().map_or(0, |p| p.chars().count()))
                .chain(display.split('\n').skip(1).map(|part| part.chars().count()))
                .map(|len| (len + per_row - 1) / per_row)
                .sum::<usize>()
        }.max(1);
        let height = rows as f32 * line_height + 10.0;
        let bounds = (cursor, cursor + height);
        cursor += height + TRANSCRIPT_ROW_GAP;
        bounds
    }).collect()
}

pub fn transcript_band<F: Fn(usize) -> bool>(
    lines: &[TranscriptLine],
    width: f32,
    viewport: f32,
    offset: f32,
    overscan: usize,
    expanded: F,
) -> (usize, usize, f32, f32) {
    if lines.is_empty() {
        return (0, 0, 0.0, 0.0);
    }
    let bounds = transcript_line_bounds(lines, width, 0.0, TRANSCRIPT_ROW_ESTIMATE, &expanded);
    let content_height = bounds.last().map_or(0.0, |b| b.1);
    let viewport = viewport.max(1.0);
    let top = (-offset).clamp(0.0, (content_height - viewport).max(0.0));
    let bottom = top + viewport;
    let first = bounds.iter().position(|&(_, b)| b > top).unwrap_or(0);
    let last = bounds.iter().rposition(|&(t, _)| t < bottom).map_or(lines.len(), |i| i + 1);
    let pad_overscan = overscan.min(lines.len());
    let start = first.saturating_sub(pad_overscan);
    let end = (last + pad_overscan).min(lines.len());
    let top_pad = bounds.get(start).map_or(0.0, |b| b.0);
    let bottom_pad = (content_height - bounds[end - 1].1).max(0.0);
    (start, end, top_pad, bottom_pad)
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
