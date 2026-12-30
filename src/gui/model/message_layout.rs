use super::TranscriptKind;

pub const USER_BUBBLE_MAX_WIDTH: f32 = 640.0;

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
