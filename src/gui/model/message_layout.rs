use super::TranscriptKind;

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
        TranscriptKind::ToolCall => "tool ",
        TranscriptKind::ToolResult => "result ",
        TranscriptKind::Notice => "notice ",
        TranscriptKind::Error => "error ",
        TranscriptKind::Diff(_) => "",
    }
}

pub fn line_at_y(bounds: &[(f32, f32)], y: f32) -> Option<usize> {
    bounds.iter().position(|&(top, bottom)| y >= top && y < bottom)
}

pub fn clamp_scroll_px(offset: f32, max_offset: f32) -> f32 {
    offset.clamp(-max_offset.max(0.0), 0.0)
}

pub fn scroll_by_pixels(offset: f32, max_offset: f32, delta: f32) -> f32 {
    clamp_scroll_px(offset + delta, max_offset)
}

pub fn at_bottom(offset: f32, max_offset: f32) -> bool {
    -offset >= max_offset - BOTTOM_TOLERANCE_PX
}

pub fn page_scroll_delta(viewport_px: f32, down: bool) -> f32 {
    let step = -(viewport_px * PAGE_SCROLL_RATIO).max(20.0);
    if down { step } else { -step }
}
