use super::paths::{OrdoError, OrdoPaths};
use super::registry;
use super::report;
use super::verify;
use std::process::Command;

fn git(dir: &str, args: &[&str]) -> (bool, String) {
    match Command::new("git").args(args).current_dir(dir).output() {
        Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string()
            + &String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => (false, e.to_string()),
    }
}

pub fn cmd_land(paths: &OrdoPaths, slug: &str, commit_msg: Option<String>) -> Result<(), OrdoError> {
    let (key, rec) = registry::get_record(paths, slug)?;
    if registry::is_busy(&rec) {
        return Err(OrdoError::new(1, format!("refusing: {} is working or blocked; wait or retire it first", key)));
    }
    let worktree = if rec.worktree.is_empty() {
        std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?.to_string_lossy().into_owned()
    } else {
        rec.worktree.clone()
    };
    if registry::git_head(&worktree).is_none() {
        return Err(OrdoError::new(1, format!("refusing: not a git repository: {}", worktree)));
    }
    if registry::git_dirty(&worktree) {
        return Err(OrdoError::new(1, format!("refusing: tree is dirty: {}; land makes no change", worktree)));
    }
    let head_before = registry::git_head(&worktree).unwrap_or_default();
    let outcome = verify::verify_record(paths, &key, None, true)?;
    if outcome.timed_out || outcome.exit != Some(0) {
        return Err(OrdoError::new(1, format!("refusing: {} acceptance failed; final untouched", key)));
    }
    if registry::git_head(&worktree).as_deref() != Some(head_before.as_str()) {
        return Err(OrdoError::new(1, "refusing: HEAD moved during acceptance; final untouched"));
    }
    let report_path = paths.out().join(format!("{}.md", key));
    let message = commit_msg.filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| report::commit_from_report(&report_path, &key));
    let (ok, err) = git(&worktree, &["add", "-A"]);
    if !ok {
        return Err(OrdoError::new(1, format!("git add failed: {}", err.trim())));
    }
    let (ok, out) = git(&worktree, &["commit", "-m", &message]);
    if !ok {
        let text = if out.contains("nothing to commit") {
            "nothing to commit".to_string()
        } else {
            format!("git commit failed: {}", out.trim())
        };
        return Err(OrdoError::new(1, text));
    }
    let mut reg = registry::load(paths)?;
    if let Some(rec) = reg.get_mut(&key) {
        rec.stage = "shipped".into();
        rec.status = "done".into();
        rec.pending = None;
        registry::touch(rec);
    }
    registry::save(paths, &reg)?;
    let short: String = registry::git_head(&worktree).unwrap_or_default().chars().take(7).collect();
    println!("landed {} in {} ({})", key, short, message);
    Ok(())
}
