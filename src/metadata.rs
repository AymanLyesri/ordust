use crate::config::credential::{auth_headers, ensure_token, force_refresh};
use crate::pricing::Pricing;
use crate::types::{check_cancelled, Config};
use crate::DEFAULT_CONTEXT_CAP;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static CONTEXT_CACHE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
static PRICING_CACHE: OnceLock<Mutex<HashMap<String, Option<Pricing>>>> = OnceLock::new();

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

fn pricing_cache() -> &'static Mutex<HashMap<String, Option<Pricing>>> {
    PRICING_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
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

fn positive_price(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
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

fn matching_entry<'a>(body: &'a Value, model: &str) -> Option<&'a Value> {
    let entries = body["data"].as_array()
        .or_else(|| body["models"].as_array())
        .or_else(|| body.as_array())?;
    entries.iter().find(|entry| {
        entry.is_object() && model_name(entry).map(|name| matches_model(name, model)).unwrap_or(false)
    })
}

pub fn parse_context_length(body: &Value, model: &str) -> Option<usize> {
    let entry = matching_entry(body, model)?;
    for field in CONTEXT_FIELDS {
        if let Some(limit) = entry.get(field).and_then(positive_limit) {
            return Some(limit);
        }
    }
    for (parent, field) in [
        ("top_provider", "context_length"),
        ("limits", "context"),
        ("limits", "max_context"),
        ("limit", "context"),
        ("limit", "max_context"),
    ] {
        if let Some(limit) = entry.get(parent).and_then(|v| v.get(field)).and_then(positive_limit) {
            return Some(limit);
        }
    }
    None
}

pub fn parse_pricing_from_models(body: &Value, model: &str) -> Option<Pricing> {
    let entry = matching_entry(body, model)?;
    let cost = entry.get("cost")?;
    let text = cost.get("text").unwrap_or(cost);
    let input = text.get("input")?;
    let output = text.get("output")?;
    let input_per_mtok = input.get("price").and_then(positive_price)?;
    let output_per_mtok = output.get("price").and_then(positive_price)?;
    let cache_read_per_mtok = input.get("cache")
        .and_then(|c| c.get("read"))
        .and_then(positive_price)
        .or_else(|| cost.get("cache_read").and_then(positive_price));
    Some(Pricing { input_per_mtok, output_per_mtok, cache_read_per_mtok })
}

fn fetch_models(config: &Config, cancel: &AtomicBool) -> Option<Value> {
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
                return serde_json::from_str(&body).ok();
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

pub fn model_pricing(config: &Config, model: &str) -> Option<Pricing> {
    let key = format!("{}|{}", config.base_url.trim_end_matches('/'), model);
    if let Some(cached) = pricing_cache().lock().unwrap().get(&key) {
        return cached.clone();
    }
    let cancel = AtomicBool::new(false);
    let pricing = fetch_models(config, &cancel).and_then(|body| parse_pricing_from_models(&body, model));
    pricing_cache().lock().unwrap().insert(key, pricing.clone());
    pricing
}

pub fn model_metadata_cancel(config: &Config, model: &str, cancel: &AtomicBool) -> (usize, Option<Pricing>) {
    if check_cancelled(cancel).is_err() {
        return (DEFAULT_CONTEXT_CAP, None);
    }
    if config.context_cap_explicit {
        return (config.context_cap, None);
    }
    let key = format!("{}|{}", config.base_url.trim_end_matches('/'), model);
    if let (Some(&cap), Some(cached)) = (cache().lock().unwrap().get(&key), pricing_cache().lock().unwrap().get(&key)) {
        return (cap, cached.clone());
    }
    let body = fetch_models(config, cancel);
    let cap = body.as_ref()
        .and_then(|json| parse_context_length(json, model))
        .unwrap_or(DEFAULT_CONTEXT_CAP);
    let pricing = body.as_ref().and_then(|json| parse_pricing_from_models(json, model));
    if check_cancelled(cancel).is_ok() {
        cache().lock().unwrap().insert(key.clone(), cap);
        pricing_cache().lock().unwrap().insert(key, pricing.clone());
    }
    (cap, pricing)
}

pub fn model_context_limit_cancel(config: &Config, model: &str, cancel: &AtomicBool) -> usize {
    model_metadata_cancel(config, model, cancel).0
}

pub fn model_context_limit(config: &Config, model: &str) -> usize {
    model_context_limit_cancel(config, model, &AtomicBool::new(false))
}
