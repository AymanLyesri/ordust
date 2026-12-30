use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static WARN_PRICE_FALLBACK: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BacktestUsage {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub reasoning: Option<u64>,
}

impl BacktestUsage {
    pub fn prompt(&self) -> u64 { self.input + self.cache_read }
    pub fn add(&mut self, other: &BacktestUsage) {
        let prev = self.reasoning;
        let empty = self.input == 0 && self.output == 0 && self.cache_read == 0 && self.cache_write == 0;
        self.input += other.input;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.output += other.output;
        self.reasoning = match (prev, other.reasoning) {
            (Some(a), Some(b)) => Some(a + b),
            (None, Some(b)) if empty => Some(b),
            _ => None,
        };
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BacktestCost {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub total: f64,
}

impl BacktestCost {
    pub fn add(&mut self, other: &BacktestCost) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.total += other.total;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CostPrice {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelMetrics {
    pub usage: BacktestUsage,
    pub cost: BacktestCost,
    pub price: Option<CostPrice>,
    pub hit_rate: f64,
}

impl Default for ModelMetrics {
    fn default() -> Self {
        Self { usage: BacktestUsage::default(), cost: BacktestCost::default(), price: None, hit_rate: 0.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionMetrics {
    pub name: String,
    pub file: String,
    pub role: String,
    pub turns: u64,
    pub usage: BacktestUsage,
    pub cost: BacktestCost,
    pub models: BTreeMap<String, ModelMetrics>,
    pub hit_rate: f64,
    pub wall_s: f64,
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agg {
    pub sessions: usize,
    pub turns: u64,
    pub wall_s: f64,
    pub usage: BacktestUsage,
    pub cost: BacktestCost,
    pub models: BTreeMap<String, ModelMetrics>,
    pub hit_rate: f64,
    pub reasoning_available: bool,
}

pub fn hit_rate(usage: &BacktestUsage) -> f64 {
    let prompt = usage.prompt();
    if prompt > 0 { usage.cache_read as f64 / prompt as f64 } else { 0.0 }
}

fn num(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_u64).or_else(|| value.and_then(Value::as_f64).map(|v| v.max(0.0) as u64)).unwrap_or(0)
}

fn fnum(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).or_else(|| value.and_then(Value::as_u64).map(|v| v as f64)).unwrap_or(0.0)
}

fn jsonl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return out; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(jsonl_files(&path));
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn parse_ts(value: Option<&Value>) -> Option<f64> {
    let text = value?.as_str()?;
    let bytes = text.as_bytes();
    if bytes.len() < 19 { return None; }
    let part = std::str::from_utf8(&bytes[..19]).ok()?;
    let y: i64 = part.get(0..4)?.parse().ok()?;
    let m: i64 = part.get(5..7)?.parse().ok()?;
    let d: i64 = part.get(8..10)?.parse().ok()?;
    let hh: i64 = part.get(11..13)?.parse().ok()?;
    let mm: i64 = part.get(14..16)?.parse().ok()?;
    let ss: i64 = part.get(17..19)?.parse().ok()?;
    let mut secs = days_from_civil(y, m, d) as f64 * 86400.0 + (hh * 3600 + mm * 60 + ss) as f64;
    if let Some(frac) = text.get(19..) {
        let frac = frac.trim_end_matches('Z');
        if let Some(dot) = frac.find('.') {
            let digits: String = frac[dot + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<f64>() {
                secs += v / 10f64.powi(digits.len() as i32);
            }
        }
    }
    Some(secs)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn iso_from_secs(secs: u64) -> String {
    let days = (secs / 86400) as i64 + 719468;
    let era = if days >= 0 { days } else { days - 146096 } / 146097;
    let doe = (days - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let sod = secs % 86400;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, sod / 3600, (sod % 3600) / 60, sod % 60)
}

fn price_data_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("ORDUST_BACKTEST_PRICE_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() { return Some(path); }
    }
    let mut candidates = Vec::new();
    if let Ok(pi) = std::env::var("ORDUST_BACKTEST_PI_BIN") {
        if let Ok(resolved) = fs::canonicalize(&pi) {
            for parent in std::iter::once(resolved.clone()).chain(resolved.ancestors().map(Path::to_path_buf)) {
                candidates.push(parent.join("packages/ai/dist/providers/data"));
            }
        }
    }
    for base in ["~/.local/lib/node_modules/pi", "/usr/local/lib/node_modules/pi", "/usr/lib/node_modules/pi"] {
        let path = if base.starts_with("~") {
            crate::backtest::task::expand_tilde(base).join("packages/ai/dist/providers/data")
        } else {
            PathBuf::from(base).join("packages/ai/dist/providers/data")
        };
        candidates.push(path);
    }
    candidates.into_iter().find(|p| p.is_dir())
}

pub fn load_prices(override_dir: Option<&Path>) -> BTreeMap<String, CostPrice> {
    let root = override_dir.map(Path::to_path_buf).or_else(price_data_dir);
    let mut prices = BTreeMap::new();
    let Some(root) = root else { return prices; };
    let Ok(entries) = fs::read_dir(&root) else { return prices; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") { continue; }
        let Ok(raw) = fs::read_to_string(&path) else { continue; };
        let Ok(data) = serde_json::from_str::<Value>(&raw) else { continue; };
        let Some(api_models) = data.as_object() else { continue; };
        for models in api_models.values() {
            let Some(models) = models.as_object() else { continue; };
            for (key, model) in models {
                let Some(cost) = model.get("cost").and_then(Value::as_object) else { continue; };
                let model_id = model.get("id").and_then(Value::as_str).map(str::to_string)
                    .unwrap_or_else(|| key.split_once(':').map(|(_, v)| v.to_string()).unwrap_or_default());
                if model_id.is_empty() { continue; }
                let provider = model.get("provider").and_then(Value::as_str)
                    .map(str::to_string).unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
                prices.insert(format!("{}/{}", provider, model_id), CostPrice {
                    input: fnum(cost.get("input")),
                    output: fnum(cost.get("output")),
                    cache_read: fnum(cost.get("cacheRead")),
                    cache_write: fnum(cost.get("cacheWrite")),
                });
            }
        }
    }
    prices
}

fn lookup_price<'a>(prices: &'a BTreeMap<String, CostPrice>, key: &str, model_name: Option<&str>) -> Option<&'a CostPrice> {
    if let Some(price) = prices.get(key) { return Some(price); }
    if !key.contains('/') {
        if let Some(name) = model_name {
            return prices.iter().find(|(k, _)| k.rsplit_once('/').map(|(_, v)| v) == Some(name)).map(|(_, v)| v);
        }
    }
    None
}

fn cost_from_price(usage: &BacktestUsage, price: &CostPrice) -> BacktestCost {
    let scale = 1e6;
    BacktestCost {
        input: usage.input as f64 * price.input / scale,
        output: usage.output as f64 * price.output / scale,
        cache_read: usage.cache_read as f64 * price.cache_read / scale,
        cache_write: usage.cache_write as f64 * price.cache_write / scale,
        total: (usage.input as f64 * price.input + usage.output as f64 * price.output
            + usage.cache_read as f64 * price.cache_read + usage.cache_write as f64 * price.cache_write) / scale,
    }
}

fn cost_from_usage(value: Option<&Value>) -> Option<BacktestCost> {
    match value {
        Some(Value::Object(map)) => {
            let mut cost = BacktestCost {
                input: fnum(map.get("input")),
                output: fnum(map.get("output")),
                cache_read: fnum(map.get("cacheRead")),
                cache_write: fnum(map.get("cacheWrite")),
                total: fnum(map.get("total")),
            };
            if cost.total == 0.0 {
                cost.total = cost.input + cost.output + cost.cache_read + cost.cache_write;
            }
            Some(cost)
        }
        Some(v) if v.is_number() => Some(BacktestCost { total: fnum(Some(v)), ..BacktestCost::default() }),
        _ => None,
    }
}

fn warn_fallback() {
    if !WARN_PRICE_FALLBACK.swap(true, Ordering::Relaxed) {
        eprintln!("warning: pi pricing data unavailable for some models; falling back to usage.cost");
    }
}

pub fn summarize_plain_records(records: &[Value], prices: &BTreeMap<String, CostPrice>, file: &str) -> SessionMetrics {
    let mut name = "unnamed".to_string();
    let mut turns = 0u64;
    let mut usage = BacktestUsage::default();
    let mut cost = BacktestCost::default();
    let mut models: BTreeMap<String, ModelMetrics> = BTreeMap::new();
    let mut stamps = Vec::new();
    for rec in records {
        let Some(rec) = rec.as_object() else { continue; };
        if let Some(ts) = parse_ts(rec.get("timestamp")) { stamps.push(ts); }
        match rec.get("type").and_then(Value::as_str) {
            Some("session_info") => {
                if let Some(found) = rec.get("name").and_then(Value::as_str) {
                    if !found.is_empty() { name = found.to_string(); }
                }
            }
            Some("message") => {
                let Some(msg) = rec.get("message").and_then(Value::as_object) else { continue; };
                if msg.get("role").and_then(Value::as_str) != Some("assistant") { continue; }
                turns += 1;
                let Some(found) = msg.get("usage").and_then(Value::as_object) else { continue; };
                let found_usage = BacktestUsage {
                    input: num(found.get("input")),
                    cache_read: num(found.get("cacheRead")),
                    cache_write: num(found.get("cacheWrite")),
                    output: num(found.get("output")),
                    reasoning: Some(num(found.get("reasoning"))),
                };
                usage.add(&found_usage);
                let model_name = msg.get("model").and_then(Value::as_str)
                    .or_else(|| rec.get("modelId").and_then(Value::as_str));
                let provider = msg.get("provider").and_then(Value::as_str)
                    .or_else(|| rec.get("provider").and_then(Value::as_str));
                let key = match (provider, model_name) {
                    (Some(p), Some(m)) => format!("{}/{}", p, m),
                    (Some(p), None) => p.to_string(),
                    (None, Some(m)) => m.to_string(),
                    (None, None) => "unknown".to_string(),
                };
                let entry = models.entry(key.clone()).or_default();
                entry.usage.add(&found_usage);
                let msg_cost = match lookup_price(prices, &key, model_name) {
                    Some(price) => {
                        entry.price = Some(price.clone());
                        cost_from_price(&found_usage, price)
                    }
                    None => {
                        warn_fallback();
                        cost_from_usage(found.get("cost")).unwrap_or_default()
                    }
                };
                entry.cost.add(&msg_cost);
                cost.add(&msg_cost);
            }
            _ => {}
        }
    }
    let wall_s = if stamps.len() >= 2 {
        let (min, max) = stamps.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        (max - min).max(0.0)
    } else { 0.0 };
    for entry in models.values_mut() { entry.hit_rate = hit_rate(&entry.usage); }
    SessionMetrics {
        name, file: file.to_string(), role: "plain".into(), turns,
        hit_rate: hit_rate(&usage), usage, cost, models, wall_s,
        start: stamps.iter().copied().reduce(f64::min).map(|v| iso_from_secs(v as u64)),
        end: stamps.iter().copied().reduce(f64::max).map(|v| iso_from_secs(v as u64)),
    }
}

pub fn collect_plain_sessions(dir: &Path, price_dir: Option<&Path>) -> Vec<SessionMetrics> {
    let prices = load_prices(price_dir);
    let mut out = Vec::new();
    for path in jsonl_files(dir) {
        let Ok(raw) = fs::read_to_string(&path) else { continue; };
        let records: Vec<Value> = raw.lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect();
        out.push(summarize_plain_records(&records, &prices, &path.display().to_string()));
    }
    out
}

pub fn collect_ordust_sessions(state_dir: &Path, price_dir: Option<&Path>, model_hint: Option<&str>) -> Vec<SessionMetrics> {
    let prices = load_prices(price_dir);
    let Ok(raw) = fs::read_to_string(state_dir.join("state.json")) else { return Vec::new(); };
    let Ok(state) = serde_json::from_str::<crate::State>(&raw) else { return Vec::new(); };
    let mut out = Vec::new();
    for agent in state.agents {
        let path = if agent.session_file.is_empty() {
            state_dir.join("sessions").join(format!("{}.jsonl", agent.id))
        } else {
            let p = PathBuf::from(&agent.session_file);
            if p.is_absolute() || p.starts_with(state_dir) { p }
            else { state_dir.join("sessions").join(p) }
        };
        let mut turns = 0u64;
        if let Ok(raw) = fs::read_to_string(&path) {
            for line in raw.lines().rev() {
                if let Ok(msgs) = serde_json::from_str::<Vec<crate::Message>>(line.trim()) {
                    turns = msgs.iter().filter(|m| m.role == "assistant").count() as u64;
                    break;
                }
            }
        }
        let end_secs = fs::metadata(&path).ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64());
        let start_secs = if agent.created > 0 { Some(agent.created as f64 / 1000.0) } else { None };
        let wall_s = match (start_secs, end_secs) {
            (Some(s), Some(e)) => (e - s).max(0.0),
            _ => 0.0,
        };
        let usage = BacktestUsage {
            input: agent.prompt_tokens.saturating_sub(agent.cached_tokens),
            cache_read: agent.cached_tokens,
            cache_write: 0,
            output: agent.completion_tokens,
            reasoning: None,
        };
        let fallback = model_hint.unwrap_or("unknown");
        let raw_model = crate::profiles::agent_model(&agent, fallback);
        let bare_model = crate::profiles::normalize_model(&raw_model).unwrap_or_else(|| raw_model.clone());
        let provider = raw_model.split_once('/').map(|(p, _)| p)
            .or_else(|| fallback.split_once('/').map(|(p, _)| p));
        let model_key = match provider {
            Some(p) => format!("{}/{}", p, bare_model),
            None => bare_model,
        };
        let model_name = model_key.rsplit_once('/').map(|(_, m)| m).unwrap_or(&model_key);
        let price = lookup_price(&prices, &model_key, Some(model_name));
        let cost = price.map(|p| cost_from_price(&usage, p))
            .unwrap_or_else(|| BacktestCost { total: agent.reported_cost, ..BacktestCost::default() });
        let role = if agent.profile.is_empty() {
            agent.name.split('-').next().unwrap_or("unnamed").to_string()
        } else { agent.profile.clone() };
        let mut models: BTreeMap<String, ModelMetrics> = BTreeMap::new();
        let entry = models.entry(model_key).or_default();
        entry.usage = usage.clone();
        entry.cost = cost.clone();
        entry.price = price.cloned();
        entry.hit_rate = hit_rate(&usage);
        out.push(SessionMetrics {
            name: agent.name, file: path.display().to_string(), role, turns,
            hit_rate: hit_rate(&usage), usage, cost, models, wall_s,
            start: start_secs.map(|v| iso_from_secs(v as u64)),
            end: end_secs.map(|v| iso_from_secs(v as u64)),
        });
    }
    out
}

pub fn aggregate(sessions: &[SessionMetrics]) -> Agg {
    let mut usage = BacktestUsage::default();
    let mut cost = BacktestCost::default();
    let mut turns = 0u64;
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut models: BTreeMap<String, ModelMetrics> = BTreeMap::new();
    let mut reasoning_available = !sessions.is_empty();
    for session in sessions {
        turns += session.turns;
        usage.add(&session.usage);
        cost.add(&session.cost);
        if session.usage.reasoning.is_none() { reasoning_available = false; }
        for (key, entry) in &session.models {
            let dest = models.entry(key.clone()).or_default();
            dest.usage.add(&entry.usage);
            dest.cost.add(&entry.cost);
            if dest.price.is_none() { dest.price = entry.price.clone(); }
        }
        if let Some(s) = session.start.as_deref() { if let Some(v) = parse_ts(Some(&Value::String(s.into()))) { starts.push(v); } }
        if let Some(e) = session.end.as_deref() { if let Some(v) = parse_ts(Some(&Value::String(e.into()))) { ends.push(v); } }
    }
    for entry in models.values_mut() { entry.hit_rate = hit_rate(&entry.usage); }
    let wall_s = if !starts.is_empty() && !ends.is_empty() {
        let min = starts.iter().copied().fold(f64::MAX, f64::min);
        let max = ends.iter().copied().fold(f64::MIN, f64::max);
        (max - min).max(0.0)
    } else { 0.0 };
    Agg {
        sessions: sessions.len(), turns, wall_s, hit_rate: hit_rate(&usage), usage, cost, models,
        reasoning_available,
    }
}
