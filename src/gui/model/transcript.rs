use super::GuiState;
use crate::Message;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    User,
    Assistant,
    ToolCall,
    ToolResult,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptLine {
    pub kind: TranscriptKind,
    pub text: String,
}

pub fn messages_to_lines(messages: &[Message]) -> Vec<TranscriptLine> {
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

pub fn context_tokens(messages: &[Message]) -> usize {
    messages.iter().map(|m| {
        let mut chars = m.content.as_deref().unwrap_or("").len()
            + m.tool_call_id.as_deref().unwrap_or("").len()
            + m.name.as_deref().unwrap_or("").len();
        if let Some(calls) = &m.tool_calls {
            for c in calls {
                chars += c.id.len() + c.function.name.len() + c.function.arguments.len();
            }
        }
        (chars + 3) / 4 + 1
    }).sum()
}

pub fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head: String = chars[..max].iter().collect();
    format!("{}…", head)
}

pub fn compact_path(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max.saturating_sub(3);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

pub fn status_bar_text(view: &GuiState) -> String {
    let (tokens, cap) = view.context_usage();
    let agent = view.selected_agent();
    let status = agent.map(|a| a.status.as_str()).unwrap_or("idle");
    let prompt = agent.map(|a| a.prompt_tokens).unwrap_or(0);
    let completion = agent.map(|a| a.completion_tokens).unwrap_or(0);
    let queued = agent
        .map(|a| view.queued.get(&a.id).copied().unwrap_or(0))
        .unwrap_or(0);
    let cwd = agent
        .map(|a| compact_path(&a.cwd, 40))
        .unwrap_or_else(|| "no workspace".into());
    let mut text = format!("{}  |  {}  |  ctx {}/{}  |  ↑{} ↓{}  |  {} queued  |  {}", view.model, status, tokens, cap, prompt, completion, queued, cwd);
    if let Some(question) = agent.and_then(|a| a.pending_question.as_deref()) {
        text.push_str(&format!("  |  needs you: {}", shorten(&question.replace(['\r', '\n'], " "), 60)));
    }
    if let Some(approval) = agent.and_then(|a| a.pending_approval.as_ref()) {
        text.push_str(&format!("  |  approval pending: {} {}", approval.tool,
            shorten(&approval.summary.replace(['\r', '\n'], " "), 60)));
    }
    text
}
