use super::TranscriptKind;

pub const SOFT_BREAK_CAP: usize = 24;
pub const SOFT_BREAK: char = '\u{200b}';

pub fn is_markdown_line(kind: TranscriptKind) -> bool {
    kind == TranscriptKind::Assistant
}

pub fn soft_break_long_tokens(s: &str, cap: usize) -> String {
    if cap == 0 {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + s.len() / cap);
    let mut run = 0usize;
    for c in s.chars() {
        if c.is_whitespace() {
            run = 0;
            out.push(c);
        } else {
            run += 1;
            if run > cap && (run - 1) % cap == 0 {
                out.push(SOFT_BREAK);
            }
            out.push(c);
        }
    }
    out
}
