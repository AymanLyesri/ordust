use crate::{Agent, Message, State, Workspace};

#[derive(Clone, Debug)]
pub enum TreeRow {
    Workspace(Workspace),
    Agent { agent: Agent, depth: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    User,
    Assistant,
    ToolCall,
    ToolResult,
    Error,
}

#[derive(Clone, Debug)]
pub struct TranscriptLine {
    pub kind: TranscriptKind,
    pub text: String,
}

pub(super) fn status_glyph(status: &str) -> &'static str {
    match status {
        "working" => "⟳",
        "done" => "✓",
        "error" => "✗",
        "idle" => "○",
        _ => "·",
    }
}

pub(super) fn tree_rows(state: &State) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for ws in &state.workspaces {
        rows.push(TreeRow::Workspace(ws.clone()));
        let mut indexed: Vec<(usize, &Agent)> = state.agents.iter().enumerate()
            .filter(|(_, a)| a.workspace == ws.id)
            .collect();
        indexed.sort_by_key(|(i, a)| (a.created, *i));
        fn visit(parent: Option<&str>, depth: usize, agents: &[(usize, &Agent)], rows: &mut Vec<TreeRow>) {
            for (_, a) in agents.iter().filter(|(_, a)| a.parent_id.as_deref() == parent) {
                rows.push(TreeRow::Agent { agent: (*a).clone(), depth });
                visit(Some(&a.id), depth + 1, agents, rows);
            }
        }
        visit(None, 0, &indexed, &mut rows);
    }
    rows
}

pub(super) fn messages_to_lines(messages: &[Message]) -> Vec<TranscriptLine> {
    let mut lines = Vec::new();
    for m in messages {
        match m.role.as_str() {
            "system" => {}
            "tool" => lines.push(TranscriptLine {
                kind: TranscriptKind::ToolResult,
                text: format!("{} {}", m.name.as_deref().unwrap_or("tool"), shorten(m.content.as_deref().unwrap_or(""), 400)),
            }),
            role => {
                if let Some(text) = m.content.as_deref().filter(|s| !s.is_empty()) {
                    lines.push(TranscriptLine {
                        kind: if role == "user" { TranscriptKind::User } else { TranscriptKind::Assistant },
                        text: text.to_string(),
                    });
                }
                if let Some(calls) = &m.tool_calls {
                    for c in calls {
                        lines.push(TranscriptLine {
                            kind: TranscriptKind::ToolCall,
                            text: format!("{} {}", c.function.name, shorten(&c.function.arguments, 200)),
                        });
                    }
                }
            }
        }
    }
    lines
}

pub(super) fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head: String = chars[..max].iter().collect();
    format!("{}…", head)
}
