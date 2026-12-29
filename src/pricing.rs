use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Pricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: Option<f64>,
}

fn number(v: &Value, key: &str, path: &str) -> Result<f64, String> {
    match v.as_f64() {
        Some(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(format!("invalid \"pricing\" in config file {}: {} must be a non-negative number", path, key)),
    }
}

pub fn parse_pricing(value: Option<&Value>, path: &str) -> Result<HashMap<String, Pricing>, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else { return Ok(HashMap::new()) };
    let map = value.as_object()
        .ok_or_else(|| format!("invalid \"pricing\" in config file {}: expected an object", path))?;
    let mut out = HashMap::new();
    for (model, entry) in map {
        let obj = entry.as_object()
            .ok_or_else(|| format!("invalid \"pricing\" in config file {}: expected an object for model {}", path, model))?;
        let input = obj.get("input_per_mtok")
            .ok_or_else(|| format!("invalid \"pricing\" in config file {}: missing input_per_mtok for model {}", path, model))?;
        let output = obj.get("output_per_mtok")
            .ok_or_else(|| format!("invalid \"pricing\" in config file {}: missing output_per_mtok for model {}", path, model))?;
        let cache_read = obj.get("cache_read_per_mtok")
            .map(|v| number(v, "cache_read_per_mtok", path))
            .transpose()?;
        out.insert(model.clone(), Pricing {
            input_per_mtok: number(input, "input_per_mtok", path)?,
            output_per_mtok: number(output, "output_per_mtok", path)?,
            cache_read_per_mtok: cache_read,
        });
    }
    Ok(out)
}

pub fn estimate_cost(
    pricing: Option<&Pricing>,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
) -> Option<f64> {
    pricing.map(|p| {
        let cached = cached_tokens.min(prompt_tokens);
        let uncached = prompt_tokens - cached;
        let cache_rate = p.cache_read_per_mtok.unwrap_or(p.input_per_mtok);
        (uncached as f64 * p.input_per_mtok + cached as f64 * cache_rate + completion_tokens as f64 * p.output_per_mtok) / 1_000_000.0
    })
}
