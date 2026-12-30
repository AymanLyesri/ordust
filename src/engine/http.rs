use crate::config::credential::{auth_headers, ensure_token, force_refresh};
use crate::types::{check_cancelled, Config, EngineEvent, EventSink, FunctionCall, Message, Phase, StreamResult, ToolCall, Usage};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) fn tool_schemas() -> Value {
    json!([
        {"type": "function", "function": {
            "name": "bash", "description": "Run a shell command for builds, tests, git, package managers, running scripts or processes, and system operations with no dedicated tool (mkdir/cp/mv/rm/etc). Do NOT use bash to read, search, or edit files; use read, write, edit, grep and glob instead. Shell file edits are blocked by tool policy.",
            "parameters": {"type": "object", "properties": {
                "command": {"type": "string"}, "timeout_s": {"type": "number"}
            }, "required": ["command"]}
        }},
        {"type": "function", "function": {
            "name": "read", "description": "Preferred over shell cat/head/tail/sed/less: read a file, optionally starting at line offset (1-based) and taking limit lines. PNG, JPEG, GIF and WebP images are attached for vision (up to 5 MB); no bash/PIL scripts needed.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}
            }, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "write", "description": "Preferred over shell redirection or tee: write content to a file, creating parent directories.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "content": {"type": "string"}
            }, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "edit", "description": "Preferred over sed -i or inline scripts: replace exact old text with new text in a file; old must occur exactly once.",
            "parameters": {"type": "object", "properties": {
                "path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}
            }, "required": ["path", "old", "new"]}
        }},
        {"type": "function", "function": {
            "name": "grep", "description": "Preferred over shell grep/rg: literal substring search across files; returns file:line: text.",
            "parameters": {"type": "object", "properties": {
                "pattern": {"type": "string"}, "path": {"type": "string"}, "glob": {"type": "string"}
            }, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "glob", "description": "Preferred over shell find/ls: find files matching a * ? ** pattern under a directory.",
            "parameters": {"type": "object", "properties": {
                "pattern": {"type": "string"}, "path": {"type": "string"}
            }, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "spawn_agent", "description": "Spawn a child agent that runs its own loop and returns its final answer.",
            "parameters": {"type": "object", "properties": {
                "prompt": {"type": "string"}, "name": {"type": "string"}, "dir": {"type": "string"},
                "role": {"type": "string", "description": "Agent profile for the child (alias: profile)"},
                "profile": {"type": "string", "description": "Agent profile for the child"}
            }, "required": ["prompt"]}
        }},
        {"type": "function", "function": {
            "name": "ask_user", "description": "Ask the human user a question and pause this turn until they reply.",
            "parameters": {"type": "object", "properties": {
                "question": {"type": "string"},
                "options": {"type": "array", "items": {"type": "string"}}
            }, "required": ["question"]}
        }}
    ])
}

const MAX_RETRY_AFTER_MS: u64 = 30_000;

static COMPRESSION_DISABLED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn gzip_payload(payload: &str) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(payload.as_bytes()).ok()?;
    let bytes = encoder.finish().ok()?;
    (bytes.len() < payload.len()).then_some(bytes)
}

fn compression_disabled(base_url: &str) -> bool {
    COMPRESSION_DISABLED.lock().unwrap().contains(base_url)
}

fn disable_compression(base_url: &str) {
    COMPRESSION_DISABLED.lock().unwrap().insert(base_url.to_string());
}

fn retry_after_ms(response: &ureq::Response) -> Option<u64> {
    let raw = response.header("retry-after")?.trim();
    let seconds: u64 = raw.parse().ok()?;
    Some(seconds.saturating_mul(1000).min(MAX_RETRY_AFTER_MS))
}

fn post_with_retries<T>(
    config: &Config,
    body: &Value,
    accept: &str,
    cancel: &AtomicBool,
    mut handle: impl FnMut(Box<dyn Read + Send>) -> Result<T, String>,
) -> Result<T, String> {
    let base_url = config.base_url.trim_end_matches('/').to_string();
    let url = format!("{}/chat/completions", base_url);
    let payload = serde_json::to_string(body).map_err(|e| format!("serialize request: {}", e))?;
    let mut last_error;
    let mut refreshed = false;
    let mut attempt = 0usize;
    loop {
        check_cancelled(cancel)?;
        let mut retry_after: Option<u64> = None;
        ensure_token(config, cancel)?;
        let compressed = if compression_disabled(&base_url) { None } else { gzip_payload(&payload) };
        let gzipped = compressed.is_some();
        let mut req = ureq::post(&url)
            .set("Content-Type", "application/json")
            .set("Accept", accept);
        if gzipped {
            req = req.set("Content-Encoding", "gzip");
        }
        let headers = auth_headers(config);
        if !headers.contains_key("Authorization") {
            req = req.set("Authorization", &format!("Bearer {}", config.api_key));
        }
        for (k, v) in &headers {
            req = req.set(k.as_str(), v.as_str());
        }
        let response = match &compressed {
            Some(bytes) => req.timeout(Duration::from_secs(config.request_timeout_s)).send_bytes(bytes),
            None => req.timeout(Duration::from_secs(config.request_timeout_s)).send_string(&payload),
        };
        match response {
            Ok(response) => return handle(Box::new(response.into_reader())),
            Err(ureq::Error::Status(401, r)) => {
                let mut detail = String::new();
                let _ = r.into_reader().take(4096).read_to_string(&mut detail);
                last_error = format!("HTTP 401: {}", detail.trim());
                if refreshed || config.credential.lock().unwrap().is_none() {
                    break;
                }
                refreshed = true;
                force_refresh(config, cancel)?;
                continue;
            }
            Err(ureq::Error::Status(code, r)) => {
                if gzipped && (code == 400 || code == 415 || code == 422) {
                    disable_compression(&base_url);
                    continue;
                }
                if code == 429 || code == 503 {
                    retry_after = retry_after_ms(&r);
                }
                let mut detail = String::new();
                let _ = r.into_reader().take(4096).read_to_string(&mut detail);
                last_error = format!("HTTP {}: {}", code, detail.trim());
                if code != 429 && !(500..600).contains(&code) {
                    break;
                }
            }
            Err(ureq::Error::Transport(t)) => last_error = format!("request failed: {}", t),
        }
        if attempt == config.max_retries {
            break;
        }
        let wait = retry_after.unwrap_or_else(|| config.retry_base_ms.saturating_mul(1u64 << attempt.min(20)));
        let deadline = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < deadline {
            check_cancelled(cancel)?;
            thread::sleep(Duration::from_millis(25).min(deadline - Instant::now()));
        }
        attempt += 1;
    }
    if refreshed {
        return Err(format!("{} (after credential refresh)", last_error));
    }
    Err(format!("{} (after {} retries)", last_error, config.max_retries))
}

pub fn parse_usage(value: &Value) -> Option<Usage> {
    let usage = &value["usage"];
    usage.is_object().then(|| Usage {
        prompt_tokens: usage["prompt_tokens"].as_u64(),
        completion_tokens: usage["completion_tokens"].as_u64(),
        cached_tokens: usage["prompt_tokens_details"]["cached_tokens"].as_u64()
            .or_else(|| usage["cached_tokens"].as_u64())
            .or_else(|| usage["prompt_cache_hit_tokens"].as_u64())
            .or_else(|| usage["cache_read_input_tokens"].as_u64()),
        reported_cost: usage["cost"].as_f64()
            .or_else(|| value["cost"].as_f64())
            .filter(|n| n.is_finite() && *n >= 0.0),
    })
}

pub(crate) fn request(config: &Config, model: &str, messages: &[Message], sink: &mut dyn EventSink, cancel: &AtomicBool) -> Result<StreamResult, String> {
    let targets = super::targets::chain(config, model);
    let total = targets.len();
    let mut errors: Vec<String> = Vec::new();
    for (idx, target) in targets.iter().enumerate() {
        check_cancelled(cancel)?;
        sink.emit(EngineEvent::Phase(Phase::Sending));
        let body = json!({
            "model": target.model,
            "stream": true,
            "stream_options": {"include_usage": true},
            "messages": messages.iter().map(Message::for_provider).collect::<Vec<_>>(),
            "tools": tool_schemas()
        });
        match post_with_retries(&target.config, &body, "text/event-stream", cancel, |reader| {
            sink.emit(EngineEvent::Phase(Phase::Sent));
            sink.emit(EngineEvent::Phase(Phase::Thinking));
            parse_sse(reader, sink, cancel)
        }) {
            Ok(result) => return Ok(result),
            Err(e) if e.contains(crate::CANCELLED) => return Err(e),
            Err(e) => {
                if total == 1 {
                    return Err(e);
                }
                if idx + 1 < total {
                    let next = &targets[idx + 1];
                    sink.emit(EngineEvent::Notice(format!(
                        "provider {} failed; falling back to {}",
                        target.label, next.label
                    )));
                }
                errors.push(format!("{}: {}", target.label, e));
            }
        }
    }
    Err(format!("{} (all {} providers failed)", errors.join("; "), total))
}

const SUMMARIZATION_SYSTEM_PROMPT: &str = "You are a context summarization assistant. Your task is to read a conversation between a user and an AI assistant, then produce a structured summary following the exact format specified.\n\nDo NOT continue the conversation. Do NOT respond to any questions in the conversation. ONLY output the structured summary.";

const SUMMARY_FORMAT: &str = "Use this EXACT format:\n\n## Goal\n[What is the user trying to accomplish? Can be multiple items if the session covers different tasks.]\n\n## Constraints & Preferences\n- [Any constraints, preferences, or requirements mentioned by user]\n- [Or \"(none)\" if none were mentioned]\n\n## Progress\n### Done\n- [x] [Completed tasks/changes]\n\n### In Progress\n- [ ] [Current work]\n\n### Blocked\n[Issues preventing progress, if any]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale]\n\n## Next Steps\n1. [Ordered list of what should happen next]\n\n## Critical Context\n- [Any data, examples, or references needed to continue]\n- [Or \"(none)\" if not applicable]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

const INITIAL_SUMMARY_PROMPT: &str = "The messages above are a conversation to summarize. Create a structured context checkpoint summary that another LLM will use to continue the work.\n\n";

const UPDATE_SUMMARY_PROMPT: &str = "The messages above are NEW conversation messages to incorporate into the existing summary provided in <previous-summary> tags.\n\nUpdate the existing structured summary with new information. RULES:\n- PRESERVE all existing information from the previous summary\n- ADD new progress, decisions, and context from the new messages\n- UPDATE the Progress section: move items from \"In Progress\" to \"Done\" when completed\n- UPDATE \"Next Steps\" based on what was accomplished\n- PRESERVE exact file paths, function names, and error messages\n- If something is no longer relevant, you may remove it\n\n";

fn truncate_for_summary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars).collect();
    format!("{}\n... [truncated]", head)
}

fn serialize_conversation(messages: &[Message]) -> String {
    let mut parts = Vec::new();
    for m in messages {
        let content = m.content.as_deref().unwrap_or("");
        match m.role.as_str() {
            "user" if !content.trim().is_empty() => parts.push(format!("[User]: {}", content)),
            "assistant" => {
                if !content.trim().is_empty() {
                    parts.push(format!("[Assistant]: {}", content));
                }
                if let Some(calls) = &m.tool_calls {
                    if !calls.is_empty() {
                        let rendered: Vec<String> = calls.iter().map(|c| {
                            let args: Value = serde_json::from_str(&c.function.arguments).unwrap_or(Value::Null);
                            let pairs: Vec<String> = args.as_object()
                                .map(|obj| obj.iter().map(|(k, v)| format!("{}={}", k, v)).collect())
                                .unwrap_or_default();
                            format!("{}({})", c.function.name, pairs.join(", "))
                        }).collect();
                        parts.push(format!("[Assistant tool calls]: {}", rendered.join("; ")));
                    }
                }
            }
            "tool" if !content.trim().is_empty() => parts.push(format!("[Tool result]: {}", truncate_for_summary(content, 2000))),
            _ => {}
        }
    }
    parts.join("\n\n")
}

pub(crate) fn summary(
    config: &Config,
    model: &str,
    oldest: &[Message],
    prior: Option<&str>,
    cancel: &AtomicBool,
) -> Result<(String, Option<Usage>), String> {
    let mut prompt = format!("<conversation>\n{}\n</conversation>\n\n", serialize_conversation(oldest));
    if let Some(prior) = prior {
        prompt.push_str(&format!("<previous-summary>\n{}\n</previous-summary>\n\n", prior));
        prompt.push_str(UPDATE_SUMMARY_PROMPT);
    } else {
        prompt.push_str(INITIAL_SUMMARY_PROMPT);
    }
    prompt.push_str(SUMMARY_FORMAT);
    let messages = vec![
        json!({"role": "system", "content": SUMMARIZATION_SYSTEM_PROMPT}),
        json!({"role": "user", "content": prompt}),
    ];
    let target = super::targets::primary(config, model);
    let body = json!({"model": target.model, "stream": false, "messages": messages});
    let raw = post_with_retries(&target.config, &body, "application/json", cancel, |mut reader| {
        let mut text = String::new();
        reader.read_to_string(&mut text).map_err(|e| format!("request failed: {}", e))?;
        Ok(text)
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| format!("invalid summary JSON: {}", e))?;
    let text = value["choices"][0]["message"]["content"].as_str()
        .or_else(|| value["choices"][0]["text"].as_str())
        .ok_or_else(|| "empty summary response".to_string())?;
    if text.trim().is_empty() {
        return Err("empty summary response".into());
    }
    Ok((text.to_string(), parse_usage(&value)))
}

fn parse_sse(raw: Box<dyn Read + Send>, sink: &mut dyn EventSink, cancel: &AtomicBool) -> Result<StreamResult, String> {
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(raw);
        let mut line = String::new();
        loop {
            line.clear();
            let result = match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => Ok(line.clone()),
                Err(e) => Err(format!("stream read failed: {}", e)),
            };
            let failed = result.is_err();
            if tx.send(result).is_err() || failed {
                break;
            }
        }
    });
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls: Vec<Option<ToolCall>> = Vec::new();
    let mut saw_done = false;
    let mut finish: Option<String> = None;
    let mut usage: Option<Usage> = None;
    let mut replying = false;

    loop {
        check_cancelled(cancel)?;
        let line = match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(e),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let Some(data) = trimmed.strip_prefix("data:") else { continue };
        let data = data.trim_start();
        if data == "[DONE]" {
            saw_done = true;
            break;
        }
        let value: Value = match serde_json::from_str(data) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if let Some(u) = parse_usage(&value) {
            usage = Some(u);
        }
        let Some(choice) = value["choices"].as_array().and_then(|a| a.first()) else { continue };
        if let Some(fr) = choice["finish_reason"].as_str() {
            finish = Some(fr.to_string());
        }
        let delta = &choice["delta"];
        if let Some(chunk) = delta["reasoning_content"].as_str().or_else(|| delta["reasoning"].as_str()) {
            if !chunk.is_empty() {
                reasoning.push_str(chunk);
                sink.emit(EngineEvent::ThinkingDelta(chunk.to_string()));
            }
        }
        if let Some(chunk) = delta["content"].as_str() {
            if !replying {
                replying = true;
                sink.emit(EngineEvent::Phase(Phase::Replying));
            }
            text.push_str(chunk);
            sink.emit(EngineEvent::TextDelta(chunk.to_string()));
        }
        if let Some(tcs) = delta["tool_calls"].as_array() {
            for tc in tcs {
                let idx = tc["index"].as_u64().unwrap_or(0) as usize;
                while calls.len() <= idx {
                    calls.push(None);
                }
                let slot = calls[idx].get_or_insert_with(|| ToolCall {
                    id: String::new(),
                    kind: "function".into(),
                    function: FunctionCall { name: String::new(), arguments: String::new() },
                });
                if let Some(id) = tc["id"].as_str() {
                    if !id.is_empty() {
                        slot.id = id.to_string();
                    }
                }
                if let Some(name) = tc["function"]["name"].as_str() {
                    slot.function.name.push_str(name);
                }
                if let Some(args) = tc["function"]["arguments"].as_str() {
                    slot.function.arguments.push_str(args);
                }
            }
        }
    }
    match finish.as_deref() {
        Some("stop") | Some("tool_calls") => Ok(StreamResult { text, reasoning, tool_calls: calls.into_iter().flatten().collect(), usage }),
        Some("length") => Err("truncated SSE: finish_reason=length".into()),
        Some(other) => Err(format!("request stopped: finish_reason={}", other)),
        None if saw_done => Err("truncated SSE: missing finish_reason".into()),
        None => Err("truncated SSE: stream ended before completion".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::gzip_payload;
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn small_payload_stays_uncompressed_and_large_payload_roundtrips() {
        assert!(gzip_payload("{}").is_none());
        let plain = "a".repeat(4096);
        let compressed = gzip_payload(&plain).unwrap();
        assert!(compressed.len() < plain.len());
        let mut decoded = String::new();
        GzDecoder::new(&compressed[..]).read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, plain);
    }
}
