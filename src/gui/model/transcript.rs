use super::{diff_view::push_tool_result, status_glyph, status_glyph_at, GuiState, Phase};
use crate::{estimate_cost, estimate_tokens, DiffClass, Message, Pricing};

pub const BASH_TOOL_BG: u32 = 0x1E1E1E;
pub const LIVE_TOOL_OUTPUT_CAP: usize = 4000;

pub fn tool_call_display(name: &str, arguments: &str) -> String {
    if name == "ask_user" {
        return String::new();
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(arguments) {
        if name == "bash" {
            if let Some(command) = value.get("command").and_then(|v| v.as_str()) {
                return format!("bash {}", shorten(command, 200));
            }
        } else if matches!(name, "read" | "write" | "edit") {
            if let Some(path) = value.get("path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                return format!("{} {}", name, shorten(path, 200));
            }
        }
    }
    format!("{} {}", name, shorten(arguments, 200))
}

pub fn tool_color(name: &str) -> Option<u32> {
    match name {
        "bash" => Some(0x7EA888),
        "write" => Some(0xA3B882),
        "edit" => Some(0xC2A66B),
        "grep" => Some(0xA18AB8),
        "glob" => Some(0x86AEB5),
        "spawn_agent" => Some(0x9990C2),
        "ask_user" => Some(0xC09A75),
        "web-search" => Some(0x9AA0A6),
        "read" => Some(0x7EA0C2),
        _ => None,
    }
}

pub fn context_percent(tokens: usize, cap: usize) -> f64 {
    if cap == 0 {
        0.0
    } else {
        (tokens as f64 / cap as f64) * 100.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    User,
    Assistant,
    Thinking,
    ToolCall,
    ToolOutput,
    ToolResult,
    Notice,
    Error,
    Diff(DiffClass),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptLine {
    pub kind: TranscriptKind,
    pub text: String,
}

impl super::transcript_list::SyncRow for TranscriptLine {
    fn revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::mem::discriminant(&self.kind).hash(&mut hasher);
        self.text.hash(&mut hasher);
        hasher.finish()
    }
}

pub fn line_bounds(index: usize, list: &gpui::ListState) -> Option<(f32, f32, f32, f32)> {
    let b = list.bounds_for_item(index)?;
    Some((b.left().as_f32(), b.top().as_f32(), b.size.width.as_f32(), b.size.height.as_f32()))
}

pub fn item_at_y(y: f32, count: usize, list: &gpui::ListState) -> usize {
    for i in 0..count {
        if let Some(b) = list.bounds_for_item(i) {
            if y >= b.top().as_f32() && y < b.bottom().as_f32() {
                return i;
            }
        }
    }
    count.saturating_sub(1)
}

pub fn messages_to_lines_with_map(messages: &[Message]) -> (Vec<TranscriptLine>, Vec<Option<usize>>) {
    let mut lines = Vec::new();
    let mut indices = Vec::new();
    for (index, m) in messages.iter().enumerate() {
        match m.role.as_str() {
            "system" => {}
            "tool" => {
                push_tool_result(&mut lines, &mut indices, index, m.name.as_deref().unwrap_or("tool"), m.content.as_deref().unwrap_or(""));
            }
            role => {
                if let Some(reasoning) = m.reasoning.as_deref().filter(|s| !s.is_empty()) {
                    lines.push(TranscriptLine {
                        kind: TranscriptKind::Thinking,
                        text: reasoning.to_string(),
                    });
                    indices.push(Some(index));
                }
                if let Some(text) = m.content.as_deref().filter(|s| !s.is_empty()) {
                    lines.push(TranscriptLine {
                        kind: if role == "user" { TranscriptKind::User } else { TranscriptKind::Assistant },
                        text: text.to_string(),
                    });
                    indices.push(Some(index));
                }
                if let Some(calls) = &m.tool_calls {
                    for c in calls {
                        let text = tool_call_display(&c.function.name, &c.function.arguments);
                        if !text.is_empty() {
                            lines.push(TranscriptLine { kind: TranscriptKind::ToolCall, text });
                            indices.push(Some(index));
                        }
                    }
                }
            }
        }
    }
    (lines, indices)
}

pub fn messages_to_lines(messages: &[Message]) -> Vec<TranscriptLine> {
    messages_to_lines_with_map(messages).0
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

pub fn format_cache_hit(cached_tokens: u64, prompt_tokens: u64) -> String {
    if prompt_tokens == 0 {
        return "cache —".into();
    }
    let pct = ((cached_tokens as f64 / prompt_tokens as f64) * 100.0).round() as u64;
    format!("cache {}%", pct.min(100))
}

pub fn format_cost(reported_cost: f64, pricing: Option<&Pricing>, prompt_tokens: u64, completion_tokens: u64, cached_tokens: u64) -> String {
    if reported_cost.is_finite() && reported_cost > 0.0 {
        return format!("${:.4}", reported_cost);
    }
    match estimate_cost(pricing, prompt_tokens, completion_tokens, cached_tokens) {
        Some(cost) if cost.is_finite() => format!("${:.4}", cost),
        _ => "$—".into(),
    }
}

pub fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Sending => "sending",
        Phase::Sent => "sent",
        Phase::Thinking => "thinking",
        Phase::Replying => "replying",
        Phase::Executing => "executing",
        Phase::Done => "done",
    }
}

pub fn status_bar_parts(view: &GuiState) -> (String, String, String, u8) {
    let (tokens, cap) = view.context_usage();
    let agent = view.selected_agent();
    let status = agent.map(|a| a.status.as_str()).unwrap_or("idle");
    let status_cell = if status == "working" {
        let label = agent.and_then(|a| view.phases.get(&a.id).copied())
            .map(phase_label).unwrap_or("working");
        let glyph = if label == "done" { status_glyph("done") } else { status_glyph_at("working", view.spinner_tick) };
        format!("{} {}", glyph, label)
    } else if status == "paused" {
        format!("{} paused", status_glyph("paused"))
    } else {
        status.to_string()
    };
    let prompt = agent.map(|a| a.prompt_tokens).unwrap_or(0);
    let completion = agent.map(|a| a.completion_tokens).unwrap_or(0);
    let queued = agent
        .map(|a| view.queued.get(&a.id).copied().unwrap_or(0))
        .unwrap_or(0);
    let cwd = agent
        .map(|a| compact_path(&a.cwd, 16))
        .unwrap_or_else(|| "no workspace".into());
    let model = view.effective_model();
    let label = format!("{}/{}", shorten(view.effective_provider(), 12), shorten(&model, 24));
    let profile = agent.map(|a| a.profile.as_str())
        .filter(|p| !p.is_empty()).unwrap_or(crate::profiles::DEFAULT_PROFILE);
    let left = format!("{} | {} | {} | {} | ctx {}/{} ({:.1}%) ", label, view.permission_mode, status_cell,
        shorten(profile, 16), tokens, cap, context_percent(tokens, cap));
    let rate = agent.map(|a| a.last_tok_s).unwrap_or(0.0);
    let cached = agent.map(|a| a.cached_tokens).unwrap_or(0);
    let reported_cost = agent.map(|a| a.reported_cost).unwrap_or(0.0);
    let cost = format_cost(reported_cost, view.pricing.get(&model), prompt, completion, cached);
    let mut right = format!(" {:.1} tok/s | {} | ↑{} ↓{} | {} | {} queued | {}",
        rate, format_cache_hit(cached, prompt), prompt, completion, cost, queued, cwd);
    if let Some(question) = agent.and_then(|a| a.pending_question.as_deref()) {
        right.push_str(&format!(" | needs you: {}", shorten(&question.replace(['\r', '\n'], " "), 36)));
    }
    if let Some(approval) = agent.and_then(|a| a.pending_approval.as_ref()) {
        right.push_str(&format!(" | approval pending: {} {}", approval.tool,
            shorten(&approval.summary.replace(['\r', '\n'], " "), 36)));
    }
    let cost_level = view.max_cost_usd.filter(|limit| *limit > 0.0).map(|limit| {
        let ratio = view.session_cost(agent) / limit;
        if ratio >= 0.9 { 2 } else if ratio >= 0.75 { 1 } else { 0 }
    }).unwrap_or(0);
    (left, String::new(), right, cost_level)
}

pub fn status_bar_hint(view: &GuiState) -> String {
    let mut parts = Vec::new();
    if view.inspect_mode {
        parts.push(super::INSPECT_HINT.to_string());
    }
    let line = view.status_line.replace(['\r', '\n'], " ");
    if !line.is_empty() {
        parts.push(shorten(&line, 40));
    }
    parts.join("  |  ")
}

pub fn status_bar_text(view: &GuiState) -> String {
    let (left, _, right, _) = status_bar_parts(view);
    let hint = status_bar_hint(view);
    if hint.is_empty() {
        format!("{}{}", left, right)
    } else {
        format!("{}{}  |  {}", left, right, hint)
    }
}
