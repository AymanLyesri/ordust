use crate::types::{check_cancelled, Config, Message, Usage};
use super::http;
use std::sync::atomic::AtomicBool;

pub(crate) const SUMMARY_PREFIX: &str = "[Conversation summary]\n";

pub(crate) fn base_message_tokens(m: &Message) -> usize {
    let mut chars = m.content.as_deref().unwrap_or("").len()
        + m.tool_call_id.as_deref().unwrap_or("").len()
        + m.name.as_deref().unwrap_or("").len();
    if let Some(calls) = &m.tool_calls {
        for c in calls {
            chars += c.id.len() + c.function.name.len() + c.function.arguments.len();
        }
    }
    (chars + 3) / 4 + 1
}

pub fn message_tokens_with_ratio(m: &Message, ratio: f32) -> usize {
    ((base_message_tokens(m) as f32) * ratio.clamp(0.5, 2.0)).round().max(1.0) as usize
}

pub fn estimate_tokens(messages: &[Message], ratio: f32) -> usize {
    messages.iter().map(|m| message_tokens_with_ratio(m, ratio)).sum()
}

pub fn calibrate_ratio(estimate: usize, prompt_tokens: u64, current: f32) -> f32 {
    if estimate == 0 || prompt_tokens == 0 {
        return current.clamp(0.5, 2.0);
    }
    (prompt_tokens as f32 / estimate as f32).clamp(0.5, 2.0)
}

pub(crate) fn is_summary(m: &Message) -> bool {
    m.role == "user" && m.content.as_deref().is_some_and(|c| c.starts_with(SUMMARY_PREFIX))
}

fn group_history(history: &[Message]) -> (Vec<Message>, usize, Vec<Vec<Message>>) {
    let system: Vec<Message> = history.iter().take_while(|m| m.role == "system").cloned().collect();
    let mut i = system.len();
    let mut prior_summary = None;
    if i < history.len() && is_summary(&history[i]) {
        prior_summary = Some(i);
        i += 1;
    }
    let mut groups: Vec<Vec<Message>> = Vec::new();
    while i < history.len() {
        let mut group = vec![history[i].clone()];
        if history[i].tool_calls.as_ref().is_some_and(|c| !c.is_empty()) {
            i += 1;
            while i < history.len() && history[i].role == "tool" {
                group.push(history[i].clone());
                i += 1;
            }
        } else {
            i += 1;
        }
        groups.push(group);
    }
    (system, prior_summary.unwrap_or(usize::MAX), groups)
}

fn deterministic_summary(oldest: &[Message], prior: Option<&str>) -> String {
    let mut notes: Vec<String> = Vec::new();
    if let Some(prior) = prior {
        notes.push(prior.trim_start_matches(SUMMARY_PREFIX).to_string());
    }
    for m in oldest {
        if let Some(content) = m.content.as_deref() {
            if !content.trim().is_empty() {
                notes.push(format!("{}: {}", m.role, content));
            }
        }
        if let Some(calls) = &m.tool_calls {
            for c in calls {
                notes.push(format!("called {} {}", c.function.name, c.function.arguments));
            }
        }
    }
    crate::tools::truncate(&notes.join(" | "), 1500)
}

pub fn compact_history(config: &Config, model: &str, history: &[Message], cancel: &AtomicBool, ratio: f32) -> Result<(Vec<Message>, Option<Usage>, bool), String> {
    compact_history_inner(config, model, history, cancel, ratio, false)
}

pub(crate) fn compact_history_manual(config: &Config, model: &str, history: &[Message], cancel: &AtomicBool, ratio: f32) -> Result<(Vec<Message>, Option<Usage>, bool), String> {
    compact_history_inner(config, model, history, cancel, ratio, true)
}

fn compact_history_inner(config: &Config, model: &str, history: &[Message], cancel: &AtomicBool, ratio: f32, force: bool) -> Result<(Vec<Message>, Option<Usage>, bool), String> {
    check_cancelled(cancel)?;
    let (system, prior_idx, groups) = group_history(history);
    let sys_tokens = estimate_tokens(&system, ratio);
    let prior = if prior_idx < history.len() {
        history[prior_idx].content.as_deref()
    } else {
        None
    };
    let prior_tokens = prior.map(|_| message_tokens_with_ratio(&Message::new("user", Some(prior.unwrap_or("").to_string())), ratio)).unwrap_or(0);
    let group_tokens: Vec<usize> = groups.iter().map(|g| estimate_tokens(g, ratio)).collect();
    let cap = crate::metadata::model_context_limit_cancel(config, model, cancel);
    check_cancelled(cancel)?;
    let total = sys_tokens + prior_tokens + group_tokens.iter().sum::<usize>();
    if groups.len() <= 1 || (!force && total <= cap) {
        return Ok((history.to_vec(), None, false));
    }
    let reserve = 128usize.min(cap / 4);
    let keep_budget = 20_000usize.min(cap.saturating_div(4)).max(1);
    let mut split = 1usize;
    let mut accumulated = 0usize;
    for idx in (1..groups.len()).rev() {
        accumulated += group_tokens[idx];
        if accumulated < keep_budget {
            continue;
        }
        if force || sys_tokens + accumulated + reserve <= cap {
            split = idx;
            break;
        }
    }
    if force && accumulated < keep_budget {
        split = (1..groups.len()).rev().find(|&i| groups[i][0].role == "user").unwrap_or(groups.len() - 1);
    }
    let oldest: Vec<Message> = groups[..split].iter().flatten().cloned().collect();
    let (summary_text, usage) = match http::summary(config, model, &oldest, prior, cancel) {
        Ok(v) => v,
        Err(_) => (deterministic_summary(&oldest, prior), None),
    };
    let mut result = system;
    result.push(Message::new("user", Some(format!("{}{}", SUMMARY_PREFIX, summary_text))));
    result.extend(groups[split..].iter().flatten().cloned());
    Ok((result, usage, true))
}
