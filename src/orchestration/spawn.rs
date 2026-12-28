use super::brief;
use super::paths::{atomic_write, OrdoError, OrdoPaths};
use super::registry::{self, Record, Registry};
use std::fs::{self, File, OpenOptions};
use std::path::Path;
use std::process::{Command, Stdio};

pub fn spawn_agent(paths: &OrdoPaths, rec: &Record, body: &str) -> Result<u32, OrdoError> {
    let brief_path = brief::write_brief(paths, &rec.family, body)?;
    let report_path = paths.out().join(format!("{}.md", rec.family));
    if report_path.exists() {
        let old = fs::read(&report_path).map_err(|e| OrdoError::new(1, e.to_string()))?;
        let prev = report_path.with_extension("prev.md");
        if fs::read(&prev).ok().as_deref() != Some(old.as_slice()) {
            atomic_write(&prev, &old)?;
        }
    }
    let bin = std::env::var("ORDUST_ORDO_AGENT_BIN").unwrap_or_else(|_| {
        std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "ordust".into())
    });
    let log_path = paths.logs().join(format!("{}.log", rec.family));
    let out = OpenOptions::new().create(true).append(true).open(&log_path)
        .map_err(|e| OrdoError::new(1, format!("cannot open {}: {}", log_path.display(), e)))?;
    let err = out.try_clone().map_err(|e| OrdoError::new(1, e.to_string()))?;
    let stdin = File::open(&brief_path).map_err(|e| OrdoError::new(1, e.to_string()))?;
    let cwd = if rec.worktree.is_empty() {
        std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?
    } else {
        Path::new(&rec.worktree).to_path_buf()
    };
    let mut cmd = Command::new(&bin);
    cmd.args(["run", "--name", &rec.family, "--profile", &rec.role,
        "--state-dir", &paths.state_dir.to_string_lossy()])
        .env("ORDUST_STATE_DIR", &paths.state_dir);
    if let Some(parent) = rec.parent_id.as_deref().filter(|s| !s.is_empty()) {
        cmd.env("ORDUST_PARENT_ID", parent);
    }
    cmd.current_dir(cwd)
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd.spawn().map_err(|e| OrdoError::new(1, format!("cannot spawn {}: {}", bin, e)))?;
    Ok(child.id())
}

pub fn queue_pending(paths: &OrdoPaths, family: &str, body: &str) -> Result<String, OrdoError> {
    let path = brief::write_pending(paths, family, body)?;
    Ok(path.to_string_lossy().into_owned())
}

pub fn promote_pending(paths: &OrdoPaths, reg: &mut Registry, key: &str) -> Result<bool, OrdoError> {
    let pending = match reg.get(key).and_then(|r| r.pending.clone()) {
        Some(p) if !p.is_empty() => p,
        _ => return Ok(false),
    };
    if reg.get(key).is_some_and(registry::is_busy) {
        return Ok(false);
    }
    let body = fs::read_to_string(&pending)
        .map_err(|e| OrdoError::new(1, format!("cannot read pending brief {}: {}", pending, e)))?;
    let pid = {
        let rec = reg.get_mut(key).ok_or_else(|| OrdoError::new(1, format!("no such slug: {}", key)))?;
        rec.pending = None;
        rec.brief = Some(paths.briefs().join(format!("{}.md", rec.family)).to_string_lossy().into_owned());
        rec.status = "working".into();
        rec.stage = "working".into();
        registry::touch(rec);
        spawn_agent(paths, rec, &body)?
    };
    if let Some(rec) = reg.get_mut(key) {
        rec.pid = Some(pid);
        registry::touch(rec);
    }
    registry::save(paths, reg)?;
    println!("promoted: {} pid {}", key, pid);
    Ok(true)
}

pub fn promote_all(paths: &OrdoPaths) -> Result<(), OrdoError> {
    let mut reg = registry::refresh(paths)?;
    let keys: Vec<String> = reg.keys().cloned().collect();
    for key in keys {
        promote_pending(paths, &mut reg, &key)?;
    }
    Ok(())
}
