use super::lock;
use super::paths::{atomic_write, OrdoError, OrdoPaths};
use super::registry::{self, Record};
use super::spawn;
use crate::profiles;
use std::fs;
use std::path::Path;

pub const REPORT_KEYS: &[&str] = &["status", "summary", "head", "tree", "worktree", "blocker", "evidence", "log"];
pub const REPORT_STATUSES: &[&str] = &["done", "blocked", "review", "abandoned"];

fn is_header_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with(['#', '-', '*', '|'])
}

pub fn violations(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(lines.len());
    if start >= lines.len() {
        return vec!["empty report; first non-empty line must start with status:".into()];
    }
    let first = lines[start].trim();
    let status = match first.strip_prefix("status:") {
        Some(v) => v.trim(),
        None => {
            out.push(format!("first non-empty line must start with status: (got {:?})", &first[..first.len().min(60)]));
            ""
        }
    };
    if status.is_empty() {
        out.push("status value is empty".into());
    } else if !REPORT_STATUSES.contains(&status) {
        out.push(format!("unsupported status value {:?} (expected {})", status, REPORT_STATUSES.join(", ")));
    }
    let mut block: Vec<(String, String)> = Vec::new();
    for line in &lines[start..] {
        if !is_header_line(line) {
            break;
        }
        let key_end = line.find(':').unwrap_or(0);
        let key = &line[..key_end];
        let valid_key = key.len() >= 2
            && key.starts_with(|c: char| c.is_ascii_lowercase())
            && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !valid_key {
            out.push(format!("malformed header line (want key: value): {:?}", &line.trim()[..line.trim().len().min(60)]));
            continue;
        }
        let value = line[key_end + 1..].trim().to_string();
        let cap = if key == "status" { 80 } else { 240 };
        if value.chars().count() > cap {
            out.push(format!("{} is {} chars (cap {})", key, value.chars().count(), cap));
        }
        if key == "log" || key == "worktree" {
            let token = value.split_whitespace().next().unwrap_or("");
            if token.chars().count() > 120 {
                out.push(format!("{} path token is {} chars (cap 120)", key, token.chars().count()));
            }
        }
        block.push((key.to_string(), value));
    }
    let mut last = -1isize;
    let mut seen = Vec::new();
    for (key, _) in &block {
        if let Some(idx) = REPORT_KEYS.iter().position(|k| *k == key) {
            if seen.contains(key) {
                out.push(format!("duplicate header key \"{}\"", key));
            } else if (idx as isize) < last {
                out.push(format!("header key \"{}\" out of canonical order", key));
            }
            seen.push(key.clone());
            last = idx as isize;
        }
    }
    if block.iter().find(|(k, _)| k == "summary").is_none_or(|(_, v)| v.is_empty()) {
        out.push("missing or empty summary header".into());
    }
    out
}

pub fn headers(content: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let lines: Vec<&str> = content.lines().collect();
    let Some(start) = lines.iter().position(|l| !l.trim().is_empty()) else { return map };
    for line in &lines[start..] {
        if !is_header_line(line) {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            map.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    map
}

pub fn cmd_report(paths: &OrdoPaths, role: &str, slug: &str, body: &str) -> Result<String, OrdoError> {
    registry::validate_role(role)?;
    registry::validate_slug(slug)?;
    if body.trim().is_empty() {
        return Err(OrdoError::new(2, "refusing: empty report body on stdin; nothing written"));
    }
    let family = registry::family(role, slug);
    let target = paths.out().join(format!("{}.md", family));
    let bad = violations(body);
    if !bad.is_empty() {
        return Err(OrdoError::new(2, format!(
            "report header invalid for {} {}: {}; canonical ordered keys {}; one key: value per line; status <=80, others <=240",
            role, slug, bad.join("; "), REPORT_KEYS.join(" "))));
    }
    let (promo, report_written) = lock::with_lock(paths, || {
        let (mut reg, dirty) = lock::load_refreshed(paths)?;
        if dirty {
            registry::save(paths, &reg)?;
        }
        let key = reg.keys().find(|k| k.as_str() == family || reg[*k].slug == slug && reg[*k].role == role)
            .cloned()
            .ok_or_else(|| OrdoError::new(1, format!("refusing: no record for {} {}; nothing written", role, slug)))?;
        let unchanged = if target.exists() {
            let existing = fs::read(&target).map_err(|e| OrdoError::new(1, e.to_string()))?;
            if existing == body.as_bytes() {
                true
            } else {
                atomic_write(&target.with_extension("prev.md"), &existing)?;
                false
            }
        } else {
            false
        };
        if !unchanged {
            atomic_write(&target, body.as_bytes())?;
        }
        let hdrs = headers(body);
        let status = hdrs.get("status").cloned().unwrap_or_else(|| "done".into());
        let stage = match status.as_str() {
            "review" => "review",
            "blocked" => "blocked",
            _ => "done",
        };
        if let Some(rec) = reg.get_mut(&key) {
            rec.status = status;
            rec.stage = stage.into();
            rec.report = Some(target.display().to_string());
            registry::touch(rec);
        }
        let promo = spawn::take_one_promotion(paths, &mut reg)?;
        registry::save(paths, &reg)?;
        Ok((promo, !unchanged))
    })?;
    if let Some(promo) = promo {
        spawn::launch_promotion(paths, promo)?;
    }
    if report_written {
        println!("report: {}", target.display());
    } else {
        println!("unchanged: {}", target.display());
    }
    Ok(target.display().to_string())
}

pub fn commit_from_report(path: &Path, slug: &str) -> String {
    fs::read_to_string(path).ok()
        .and_then(|raw| violations(&raw).is_empty().then(|| headers(&raw).get("head").cloned()).flatten())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("ordust: land {}", slug))
}

pub fn report_status(rec: &Record) -> String {
    rec.status.clone()
}

pub fn known_roles() -> &'static [&'static str] {
    profiles::KNOWN_PROFILES
}
