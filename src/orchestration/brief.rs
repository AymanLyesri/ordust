use super::paths::{atomic_write, OrdoError, OrdoPaths};
use super::registry;
use std::path::{Path, PathBuf};

pub const HEADER_KEYS: &[&str] = &["lands:", "seam-owner:"];
pub const WORKER_CHECK_HEADING: &str = "## Verifiable check";

fn has_worker_check(body: &str) -> bool {
    let mut in_check = false;
    let mut fence = false;
    let mut content = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            if in_check && !fence {
                break;
            }
            in_check = trimmed == WORKER_CHECK_HEADING;
            continue;
        }
        if !in_check {
            continue;
        }
        if trimmed.starts_with("```") {
            if fence {
                return content;
            }
            fence = true;
            continue;
        }
        if fence && !trimmed.is_empty() {
            content = true;
        }
    }
    false
}

pub fn validate(body: &str, role: &str) -> Result<(), OrdoError> {
    if body.trim().is_empty() {
        return Err(OrdoError::new(2, "refusing: empty brief body on stdin; nothing written"));
    }
    let head: Vec<&str> = body.lines().take(10)
        .take_while(|line| !line.trim_start().starts_with("```"))
        .collect();
    let missing: Vec<&str> = HEADER_KEYS.iter().copied()
        .filter(|key| !head.iter().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with(key) && trimmed[key.len()..].trim_start().starts_with(|c: char| !c.is_whitespace())
                && !trimmed[key.len()..].trim().is_empty()
        }))
        .collect();
    if !missing.is_empty() {
        return Err(OrdoError::new(2, format!(
            "refusing: brief missing header(s): {}; add lands: and seam-owner: header lines; nothing written",
            missing.join(", "))));
    }
    if role == "worker" && !has_worker_check(body) {
        return Err(OrdoError::new(2, "refusing: worker brief requires a fenced ## Verifiable check block; nothing written"));
    }
    Ok(())
}

pub fn convention(report_path: &Path) -> String {
    format!(
        "\n## Report\nWhen the work is done or blocked, write your report to {}:\n\
         Long tasks: milestone commentary in {}, not in the report.\n\
         Report header, canonical ordered keys, one key: value per line, applicable keys only: \
         status: summary: head: tree: worktree: blocker: evidence: log:\n\
         Value rules: head: = rtk bypass git rev-parse --short HEAD; worktree: = pwd; \
         blocker: = none or one line with one choice; status: role values; role extra keys ok.\n\
         Report body: last 100 lines.\n\
         Caps: status <=80 chars; others <=240 (log/worktree token <=120).\n\
         log: name the path holding the full acceptance output.\n\
         The file is the deliverable; do not paste the report into chat.\n",
        report_path.display(),
        report_path.with_extension("progress.md").display()
    )
}

pub fn write_brief(paths: &OrdoPaths, family: &str, body: &str) -> Result<PathBuf, OrdoError> {
    registry::validate_family(family)?;
    validate(body, family.split_once('-').map(|(r, _)| r).unwrap_or(""))?;
    let brief_path = paths.briefs().join(format!("{}.md", family));
    let report_path = paths.out().join(format!("{}.md", family));
    let full = format!("{}{}", body.trim_end(), convention(&report_path));
    atomic_write(&brief_path, full.as_bytes())?;
    Ok(brief_path)
}

pub fn write_pending(paths: &OrdoPaths, family: &str, body: &str) -> Result<PathBuf, OrdoError> {
    registry::validate_family(family)?;
    validate(body, family.split_once('-').map(|(r, _)| r).unwrap_or(""))?;
    let path = paths.pending().join(format!("{}.{}.md", family, super::paths::unique_tag()));
    atomic_write(&path, body.as_bytes())?;
    Ok(path)
}
