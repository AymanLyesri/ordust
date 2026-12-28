use super::{shorten, TranscriptKind, TranscriptLine};
use crate::diff::{diff_stats, format_diff_entry, parse_unified_diff, DIFF_MAX_LINES};

pub const DIFF_COLLAPSE_LINES: usize = 30;

pub fn push_tool_result(
    lines: &mut Vec<TranscriptLine>,
    indices: &mut Vec<Option<usize>>,
    index: usize,
    name: &str,
    content: &str,
) {
    if let Some(entries) = parse_unified_diff(content, DIFF_MAX_LINES) {
        let (added, deleted) = diff_stats(&entries);
        let summary = content.lines().next().unwrap_or(name);
        lines.push(TranscriptLine {
            kind: TranscriptKind::ToolResult,
            text: format!("{}  +{} -{}", shorten(summary, 120), added, deleted),
        });
        indices.push(Some(index));
        for entry in entries {
            lines.push(TranscriptLine {
                kind: TranscriptKind::Diff(entry.class),
                text: format_diff_entry(&entry),
            });
            indices.push(Some(index));
        }
    } else {
        lines.push(TranscriptLine {
            kind: TranscriptKind::ToolResult,
            text: format!("{} {}", name, shorten(content, 400)),
        });
        indices.push(Some(index));
    }
}

pub fn diff_collapse_plan(lines: &[TranscriptLine], expanded: &std::collections::HashSet<usize>) -> (std::collections::HashSet<usize>, Vec<(usize, usize, usize)>) {
    let mut hidden = std::collections::HashSet::new();
    let mut toggles = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !matches!(lines[i].kind, TranscriptKind::Diff(_)) {
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && matches!(lines[i].kind, TranscriptKind::Diff(_)) {
            i += 1;
        }
        let count = i - start;
        if count <= DIFF_COLLAPSE_LINES {
            continue;
        }
        let key = start;
        if expanded.contains(&key) {
            toggles.push((start + count - 1, key, 0));
        } else {
            let omitted = count - DIFF_COLLAPSE_LINES;
            for idx in start + DIFF_COLLAPSE_LINES..i {
                hidden.insert(idx);
            }
            toggles.push((start + DIFF_COLLAPSE_LINES - 1, key, omitted));
        }
    }
    (hidden, toggles)
}
