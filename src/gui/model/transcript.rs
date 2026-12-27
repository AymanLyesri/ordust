use super::{status_glyph_at, GuiState};
use crate::{estimate_cost, estimate_tokens, Message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    User,
    Assistant,
    ToolCall,
    ToolResult,
    Notice,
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

pub fn context_tokens_with_ratio(messages: &[Message], ratio: f32) -> usize {
    estimate_tokens(messages, ratio)
}

pub fn context_tokens(messages: &[Message]) -> usize {
    context_tokens_with_ratio(messages, 1.0)
}

pub fn context_bar_level(tokens: usize, cap: usize) -> u8 {
    if cap == 0 {
        return 0;
    }
    let pct = tokens as f32 / cap as f32;
    if pct >= 0.9 { 2 } else if pct >= 0.75 { 1 } else { 0 }
}

pub fn context_bar(tokens: usize, cap: usize) -> (String, u8) {
    let level = context_bar_level(tokens, cap);
    let filled = if cap == 0 {
        0
    } else {
        (tokens.saturating_mul(10) / cap).min(10)
    };
    (format!("[{}{}]", "█".repeat(filled), "░".repeat(10 - filled)), level)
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

pub fn status_bar_parts(view: &GuiState) -> (String, String, String, u8) {
    let (tokens, cap) = view.context_usage();
    let (bar, level) = context_bar(tokens, cap);
    let agent = view.selected_agent();
    let status = agent.map(|a| a.status.as_str()).unwrap_or("idle");
    let status_cell = if status == "working" {
        format!("{} {}", status_glyph_at(status, view.spinner_tick), status)
    } else {
        status.to_string()
    };
    let prompt = agent.map(|a| a.prompt_tokens).unwrap_or(0);
    let completion = agent.map(|a| a.completion_tokens).unwrap_or(0);
    let queued = agent
        .map(|a| view.queued.get(&a.id).copied().unwrap_or(0))
        .unwrap_or(0);
    let cwd = agent
        .map(|a| compact_path(&a.cwd, 40))
        .unwrap_or_else(|| "no workspace".into());
    let model = view.effective_model();
    let left = format!("{}  |  {}  |  ctx {}/{} ", shorten(model, 40), status_cell, tokens, cap);
    let mut right = format!("  |  ↑{} ↓{}  |  {} queued  |  {}", prompt, completion, queued, cwd);
    if let Some(cost) = estimate_cost(view.pricing.get(model), prompt, completion) {
        right.push_str(&format!("  |  ${:.4}", cost));
    }
    if let Some(question) = agent.and_then(|a| a.pending_question.as_deref()) {
        right.push_str(&format!("  |  needs you: {}", shorten(&question.replace(['\r', '\n'], " "), 60)));
    }
    if let Some(approval) = agent.and_then(|a| a.pending_approval.as_ref()) {
        right.push_str(&format!("  |  approval pending: {} {}", approval.tool,
            shorten(&approval.summary.replace(['\r', '\n'], " "), 60)));
    }
    (left, bar, right, level)
}

pub fn status_bar_text(view: &GuiState) -> String {
    let (left, bar, right, _) = status_bar_parts(view);
    format!("{}{}{}", left, bar, right)
}
