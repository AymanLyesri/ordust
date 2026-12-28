use super::metrics::{self, Agg, BacktestUsage, ModelMetrics, SessionMetrics};
use super::runner::{ArmOutcome, ArmPlan};
use super::BacktestPlan;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const NOTE: &str = "note: ordust does not persist per-message timestamps or reasoning token counts; reasoning is unavailable and ordust wall uses Agent.created to session file mtime";

fn group<'a, F>(sessions: &'a [SessionMetrics], key: F) -> BTreeMap<String, Vec<&'a SessionMetrics>>
where F: Fn(&'a SessionMetrics) -> &'a str {
    let mut groups: BTreeMap<String, Vec<&SessionMetrics>> = BTreeMap::new();
    for s in sessions { groups.entry(key(s).to_string()).or_default().push(s); }
    groups
}

fn to_owned(sessions: Vec<&SessionMetrics>) -> Vec<SessionMetrics> {
    sessions.into_iter().cloned().collect()
}

fn arm_json(plan: &ArmPlan, outcome: &ArmOutcome) -> Value {
    let mut map = serde_json::to_value(plan).unwrap_or_default().as_object().cloned().unwrap_or_default();
    if let Some(extra) = serde_json::to_value(outcome).unwrap_or_default().as_object() {
        for (k, v) in extra { map.insert(k.clone(), v.clone()); }
    }
    Value::Object(map)
}

pub fn to_json(plan: &BacktestPlan, plain: &ArmOutcome, ordust: &ArmOutcome) -> Value {
    let roles: BTreeMap<String, Agg> = group(&ordust.sessions, |s| s.role.as_str())
        .into_iter().map(|(k, v)| (k, metrics::aggregate(&to_owned(v)))).collect();
    let all: Vec<SessionMetrics> = plain.sessions.iter().chain(ordust.sessions.iter()).cloned().collect();
    let agents: BTreeMap<String, Agg> = group(&all, |s| s.name.as_str())
        .into_iter().map(|(k, v)| (k, metrics::aggregate(&to_owned(v)))).collect();
    let ratio = |a: f64, b: f64| -> Value {
        if b > 0.0 { json!(Some(a / b)) } else { Value::Null }
    };
    let plain_cost = plain.aggregate.cost.total;
    let ordust_cost = ordust.aggregate.cost.total;
    json!({
        "task_file": plan.task_file,
        "scratch": plan.scratch_root,
        "timeout_s": plan.timeout_s,
        "dry_run": false,
        "plain": arm_json(&plan.plain, plain),
        "ordust": arm_json(&plan.ordust, ordust),
        "roles": roles,
        "agents": agents,
        "ratios": {
            "cost": ratio(ordust_cost, plain_cost),
            "turns": ratio(ordust.aggregate.turns as f64, plain.aggregate.turns as f64),
            "prompt": ratio(ordust.aggregate.usage.prompt() as f64, plain.aggregate.usage.prompt() as f64),
            "output": ratio(ordust.aggregate.usage.output as f64, plain.aggregate.usage.output as f64)
        },
        "cost_ratio": if plain_cost > 0.0 { format!("{:.2}x", ordust_cost / plain_cost) } else { "n/a".into() },
        "note": NOTE
    })
}

fn usage_row(label: &str, agg: &Agg) -> String {
    let reasoning = agg.usage.reasoning.map(|v| v.to_string())
        .unwrap_or_else(|| "unavailable".to_string());
    format!("{:<18} sessions={:<2} turns={:<3} wall={:<7} prompt={} input={} cacheRead={} cacheWrite={} output={} reasoning={} hit={:.1}%",
        label, agg.sessions, agg.turns, format!("{:.3}", agg.wall_s),
        agg.usage.prompt(), agg.usage.input, agg.usage.cache_read, agg.usage.cache_write,
        agg.usage.output, reasoning, agg.hit_rate * 100.0)
}

fn cost_row(label: &str, agg: &Agg) -> String {
    format!("{:<18} input=${:.6} output=${:.6} cacheRead=${:.6} cacheWrite=${:.6} total=${:.6} hit={:.1}%",
        label, agg.cost.input, agg.cost.output, agg.cost.cache_read, agg.cost.cache_write,
        agg.cost.total, agg.hit_rate * 100.0)
}

fn model_row(key: &str, entry: &ModelMetrics) -> String {
    let price = entry.price.as_ref().map(|p| format!("price={},{},{},{}",
        p.input, p.output, p.cache_read, p.cache_write)).unwrap_or_else(|| "price=unavailable".into());
    format!("{:<40} {} input={} output={} cacheRead={} hit={:.1}% total=${:.6}",
        key, price, entry.usage.input, entry.usage.output, entry.usage.cache_read,
        entry.hit_rate * 100.0, entry.cost.total)
}

fn token_fields(usage: &BacktestUsage) -> String {
    let reasoning = usage.reasoning.map(|v| v.to_string()).unwrap_or_else(|| "unavailable".into());
    format!("input={} cacheRead={} cacheWrite={} output={} reasoning={} prompt={} hit={:.1}%",
        usage.input, usage.cache_read, usage.cache_write, usage.output, reasoning,
        usage.prompt(), metrics::hit_rate(usage) * 100.0)
}

fn agent_detail_lines(agent: &str, arm: &str, role: &str, rows: Vec<&SessionMetrics>) -> Vec<String> {
    let agg = metrics::aggregate(&to_owned(rows.clone()));
    let models = if agg.models.is_empty() { "none".into() } else { agg.models.keys().cloned().collect::<Vec<_>>().join(",") };
    let mut lines = vec![
        format!("  agent={} arm={} role={} models={} sessions={} turns={} wall_s={:.3}",
            agent, arm, role, models, agg.sessions, agg.turns, agg.wall_s),
        format!("    tokens {}", token_fields(&agg.usage)),
        format!("    cost total=${:.6}", agg.cost.total),
    ];
    for s in rows {
        lines.push(format!("    session file={} start={} end={} turns={} wall_s={:.3} tokens {} cost total=${:.6}",
            s.file, s.start.as_deref().unwrap_or("none"), s.end.as_deref().unwrap_or("none"),
            s.turns, s.wall_s, token_fields(&s.usage), s.cost.total));
    }
    lines
}

pub fn print_dry_run(plan: &BacktestPlan, json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(&json!({
            "dry_run": true,
            "task_file": plan.task_file,
            "scratch": plan.scratch_root,
            "timeout_s": plan.timeout_s,
            "prompt": plan.prompt,
            "ordust_prompt": plan.ordust_prompt,
            "plain": plan.plain,
            "ordust": plan.ordust
        })).unwrap());
        return;
    }
    println!("plain arm plan:");
    println!("  cwd: {}", plan.plain.cwd);
    println!("  cmd: {}", plan.plain.argv.join(" "));
    println!("  objective: {}", plan.plain.objective_cmd);
    println!("ordust arm plan:");
    println!("  cwd: {}", plan.ordust.cwd);
    println!("  state: {}", plan.ordust.state_dir.as_deref().unwrap_or(""));
    println!("  cmd: {}", plan.ordust.argv.join(" "));
    println!("  objective: {}", plan.ordust.objective_cmd);
    println!("  task: {}", plan.task_file);
    println!("  prompt: {}", plan.prompt.trim());
    println!("  ordust prompt: {}", plan.ordust_prompt.trim().lines().last().unwrap_or(""));
}

pub fn print_report(plan: &BacktestPlan, plain: &ArmOutcome, ordust: &ArmOutcome, json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(&to_json(plan, plain, ordust)).unwrap());
        return;
    }
    let roles: BTreeMap<String, Agg> = group(&ordust.sessions, |s| s.role.as_str())
        .into_iter().map(|(k, v)| (k, metrics::aggregate(&to_owned(v)))).collect();
    let ordust_agents: BTreeMap<String, Agg> = group(&ordust.sessions, |s| s.name.as_str())
        .into_iter().map(|(k, v)| (k, metrics::aggregate(&to_owned(v)))).collect();
    println!("task: {}  scratch: {}", plan.task_file, plan.scratch_root);
    println!("arm   status     objective  elapsed_s");
    for (label, result) in [("plain", plain), ("ordust", ordust)] {
        println!("{:<5} {:<10} {:<9}  {:.3}", label, result.status,
            if result.objective_pass { "pass" } else { "fail" }, result.elapsed_s);
    }
    println!("plain arm usage:");
    println!("  {}", usage_row("total", &plain.aggregate));
    println!("ordust arm usage:");
    println!("  {}", usage_row("total", &ordust.aggregate));
    println!("ordust per role:");
    for (role, agg) in &roles { println!("  {}", usage_row(role, agg)); }
    println!("ordust per agent:");
    for (agent, agg) in &ordust_agents { println!("  {}", usage_row(agent, agg)); }
    println!("plain arm cost:");
    println!("  {}", cost_row("total", &plain.aggregate));
    println!("ordust arm cost:");
    println!("  {}", cost_row("total", &ordust.aggregate));
    println!("ordust per role cost:");
    for (role, agg) in &roles { println!("  {}", cost_row(role, agg)); }
    let plain_cost = plain.aggregate.cost.total;
    let ordust_cost = ordust.aggregate.cost.total;
    let ratio = if plain_cost > 0.0 { format!("{:.2}x", ordust_cost / plain_cost) } else { "n/a".into() };
    println!("cost ratio: ordust/plain={} (plain=${:.6} ordust=${:.6})", ratio, plain_cost, ordust_cost);
    let mut models = plain.aggregate.models.clone();
    for (key, entry) in &ordust.aggregate.models {
        let dest = models.entry(key.clone()).or_default();
        dest.usage.add(&entry.usage);
        dest.cost.add(&entry.cost);
        dest.hit_rate = metrics::hit_rate(&dest.usage);
        if dest.price.is_none() { dest.price = entry.price.clone(); }
    }
    println!("per-model summary:");
    for (key, entry) in &models { println!("  {}", model_row(key, entry)); }
    println!("per-agent detail:");
    for (agent, rows) in group(&plain.sessions, |s| s.name.as_str()) {
        let role = if agent == "bench-plain" { "plain" } else { agent.split('-').next().unwrap_or(&agent) };
        for line in agent_detail_lines(&agent, "plain", role, rows) { println!("{}", line); }
    }
    for (agent, rows) in group(&ordust.sessions, |s| s.name.as_str()) {
        let role = rows.first().map(|s| s.role.as_str()).unwrap_or("ordust");
        for line in agent_detail_lines(&agent, "ordust", role, rows) { println!("{}", line); }
    }
    for (label, result) in [("plain", plain), ("ordust", ordust)] {
        if !result.objective_pass && !result.objective_tail.is_empty() {
            eprintln!("{} arm objective output (last lines):", label);
            for line in &result.objective_tail { eprintln!("  {}", line); }
        }
    }
    println!("{}", NOTE);
    println!("scratch root kept: {}", plan.scratch_root);
}
