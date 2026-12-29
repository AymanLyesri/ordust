use super::lock;
use super::paths::OrdoError;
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

pub fn cmd_land(paths: &super::paths::OrdoPaths, slug: &str, commit_msg: Option<String>) -> Result<(), OrdoError> {
    lock::with_commit_lock(paths, || {
        let (key, worktree, head_before) = lock::with_lock(paths, || {
            let (reg, dirty) = lock::load_refreshed(paths)?;
            if dirty {
                registry::save(paths, &reg)?;
            }
            let key = registry::find_key(&reg, slug)
                .ok_or_else(|| OrdoError::new(1, format!("no such slug: {}", slug)))?;
            let rec = &reg[&key];
            if registry::is_busy(rec, &key) {
                return Err(OrdoError::new(1, format!("refusing: {} is working or blocked; wait or retire it first", key)));
            }
            let worktree = if rec.worktree.is_empty() {
                registry::canonical_dir(&std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?
                    .to_string_lossy())?
            } else {
                registry::canonical_dir(&rec.worktree)?
            };
            let Some(head) = registry::git_head(&worktree) else {
                return Err(OrdoError::new(1, format!("refusing: not a git repository: {}", worktree)));
            };
            if registry::git_dirty(&worktree) {
                return Err(OrdoError::new(1, format!("refusing: tree is dirty: {}; land makes no change", worktree)));
            }
            Ok((key, worktree, head))
        })?;
        let outcome = verify::verify_record(paths, &key, None, true)?;
        if outcome.timed_out || outcome.exit != Some(0) {
            return Err(OrdoError::new(1, format!("refusing: {} acceptance failed; final untouched", key)));
        }
        lock::with_lock(paths, || {
            let (reg, dirty) = lock::load_refreshed(paths)?;
            if dirty {
                registry::save(paths, &reg)?;
            }
            if reg.get(&key).is_some_and(|rec| registry::is_busy(rec, &key)) {
                return Err(OrdoError::new(1, format!("refusing: {} became busy during acceptance", key)));
            }
            if registry::git_head(&worktree).as_deref() != Some(head_before.as_str()) {
                return Err(OrdoError::new(1, "refusing: HEAD moved during acceptance; final untouched"));
            }
            Ok(())
        })?;
        let message = if registry::git_dirty(&worktree) {
            let message = commit_msg.filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| report::commit_from_report(&paths.out().join(format!("{}.md", key)), &key));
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
            message
        } else {
            registry::git_output(&worktree, &["log", "-1", "--pretty=%s"]).unwrap_or_default()
        };
        lock::with_registry(paths, |reg| {
            if let Some(rec) = reg.get_mut(&key) {
                rec.stage = "shipped".into();
                rec.status = "done".into();
                rec.pending = None;
                registry::touch(rec);
            }
            Ok(())
        })?;
        let short: String = registry::git_head(&worktree).unwrap_or_default().chars().take(7).collect();
        println!("landed {} in {} ({})", key, short, message);
        Ok(())
    })
}
