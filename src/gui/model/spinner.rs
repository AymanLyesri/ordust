use super::{format_tree_row, status_glyph, TreeRow, WAITING_GLYPH};

pub const SPINNER_FRAMES: [&str; 5] = ["●", "◐", "◓", "◑", "◒"];

pub fn spinner_frame(tick: usize) -> &'static str {
    SPINNER_FRAMES[tick % SPINNER_FRAMES.len()]
}

pub fn status_glyph_at(status: &str, tick: usize) -> &'static str {
    if status == "working" { spinner_frame(tick) } else { status_glyph(status) }
}

pub fn tree_glyph_at(row: &TreeRow, tick: usize) -> &'static str {
    match row {
        TreeRow::Agent { agent, glyph, .. } => {
            if *glyph == WAITING_GLYPH {
                WAITING_GLYPH
            } else if agent.status == "working" {
                spinner_frame(tick)
            } else { *glyph }
        }
        _ => " ",
    }
}

pub fn format_tree_row_at(row: &TreeRow, queued: usize, tick: usize) -> String {
    let text = format_tree_row(row, queued);
    match row {
        TreeRow::Agent { agent, glyph, .. } if *glyph != WAITING_GLYPH && agent.status == "working" => {
            let glyph = status_glyph("working");
            format!("{}{}", spinner_frame(tick), text.strip_prefix(glyph).unwrap_or(&text))
        }
        _ => text,
    }
}
