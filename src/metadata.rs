use crate::config::credential::{auth_headers, ensure_token, force_refresh};
use crate::types::{check_cancelled, Config};
use crate::DEFAULT_CONTEXT_CAP;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static CONTEXT_CACHE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();

const CONTEXT_FIELDS: &[&str] = &[
    "context_length",
    "context_window",
    "max_context_length",
    "max_context_tokens",
    "max_model_len",
    "context",
    "input_token_limit",
];

fn cache() -> &'static Mutex<HashMap<String, usize>> {
    CONTEXT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn positive_limit(value: &Value) -> Option<usize> {
    match value {
        Value::Number(n) => n.as_u64().and_then(|v| usize::try_from(v).ok()).filter(|v| *v > 0),
        Value::String(s) => {
            let trimmed = s.trim();
            trimmed.parse::<usize>().ok()
                .or_else(|| trimmed.parse::<f64>().ok().filter(|f| f.is_finite() && *f > 0.0).map(|f| f as usize))
                .filter(|v| *v > 0)
        }
        _ => None,
    }
}

fn model_name(value: &Value) -> Option<&str> {
    value.get("id").or_else(|| value.get("model")).or_else(|| value.get("name")).and_then(Value::as_str)
}

fn strip_provider(name: &str) -> &str {
    name.rsplit_once('/').map(|(_, rest)| rest).unwrap_or(name)
}

fn matches_model(candidate: &str, model: &str) -> bool {
    candidate == model
        || strip_provider(candidate) == strip_provider(model)
        || candidate == strip_provider(model)
        || strip_provider(candidate) == model
}

pub fn parse_context_length(body: &Value, model: &str) -> Option<usize> {
    let entries = body["data"].as_array()
        .or_else(|| body["models"].as_array())
        .or_else(|| body.as_array())?;
    for entry in entries {
        if !entry.is_object() || model_name(entry).map(|name| !matches_model(name, model)).unwrap_or(true) {
            continue;
        }
        for field in CONTEXT_FIELDS {
            if let Some(limit) = entry.get(field).and_then(positive_limit) {
                return Some(limit);
            }
        }
        for (parent, field) in [("top_provider", "context_length"), ("limits", "context"), ("limits", "max_context")] {
            if let Some(limit) = entry.get(parent).and_then(|v| v.get(field)).and_then(positive_limit) {
                return Some(limit);
            }
        }
    }
    None
}

fn fetch_context_length(config: &Config, model: &str, cancel: &AtomicBool) -> Option<usize> {
    check_cancelled(cancel).ok()?;
    ensure_token(config, cancel).ok()?;
    check_cancelled(cancel).ok()?;
    let url = format!("{}/models", config.base_url.trim_end_matches('/'));
    let timeout = Duration::from_secs(config.request_timeout_s.min(10).max(1));
    let mut refreshed = false;
    loop {
        check_cancelled(cancel).ok()?;
        let mut req = ureq::get(&url).set("Accept", "application/json");
        let headers = auth_headers(config);
        if !headers.contains_key("Authorization") {
            req = req.set("Authorization", &format!("Bearer {}", config.api_key));
        }
        for (k, v) in &headers {
            req = req.set(k.as_str(), v.as_str());
        }
        for (k, v) in &config.headers {
            req = req.set(k.as_str(), v.as_str());
        }
        match req.timeout(timeout).call() {
            Ok(response) => {
                check_cancelled(cancel).ok()?;
                let mut body = String::new();
                let _ = response.into_reader().take(2 * 1024 * 1024).read_to_string(&mut body);
                check_cancelled(cancel).ok()?;
                let json: Value = serde_json::from_str(&body).ok()?;
                return parse_context_length(&json, model);
            }
            Err(ureq::Error::Status(401, _)) => {
                check_cancelled(cancel).ok()?;
                if refreshed || !config.credential.lock().map(|c| c.is_some()).unwrap_or(false) {
                    return None;
                }
                refreshed = true;
                force_refresh(config, cancel).ok()?;
                check_cancelled(cancel).ok()?;
            }
            Err(_) => return None,
        }
    }
}

pub fn model_context_limit_cancel(config: &Config, model: &str, cancel: &AtomicBool) -> usize {
    if check_cancelled(cancel).is_err() {
        return DEFAULT_CONTEXT_CAP;
    }
    if config.context_cap_explicit {
        return config.context_cap;
    }
    let key = format!("{}|{}", config.base_url.trim_end_matches('/'), model);
    if let Some(&cap) = cache().lock().unwrap().get(&key) {
        return cap;
    }
    let cap = fetch_context_length(config, model, cancel).unwrap_or(DEFAULT_CONTEXT_CAP);
    if check_cancelled(cancel).is_ok() {
        cache().lock().unwrap().insert(key, cap);
    }
    cap
}

pub fn model_context_limit(config: &Config, model: &str) -> usize {
    model_context_limit_cancel(config, model, &AtomicBool::new(false))
}
