use super::brief;
use super::lock;
use super::paths::{atomic_write, OrdoError, OrdoPaths};
use super::registry::{self, Record, Registry};
use std::fs::{self, File, OpenOptions};
use std::path::Path;
use std::process::{Command, Stdio};

pub struct PendingLaunch {
    pub key: String,
    pub rec: Record,
    pub body: String,
    pub pending: String,
}

fn agent_bin() -> String {
    std::env::var("ORDUST_ORDO_AGENT_BIN").unwrap_or_else(|_| {
        std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "ordust".into())
    })
}

fn resolve_bin(bin: &str) -> Result<String, OrdoError> {
    if bin.contains('/') {
        let p = Path::new(bin);
        let full = if p.is_absolute() { p.to_path_buf() } else {
            std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?.join(p)
        };
        return Ok(full.to_string_lossy().into_owned());
    }
    Ok(bin.to_string())
}

pub fn spawn_agent(paths: &OrdoPaths, rec: &Record, body: &str) -> Result<u32, OrdoError> {
    registry::validate_family(&rec.family)?;
    let cwd = if rec.worktree.is_empty() {
        registry::canonical_dir(&std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?
            .to_string_lossy())?
    } else {
        registry::canonical_dir(&rec.worktree)?
    };
    let brief_path = brief::write_brief(paths, &rec.family, body)?;
    let report_path = paths.out().join(format!("{}.md", rec.family));
    if report_path.exists() {
        let old = fs::read(&report_path).map_err(|e| OrdoError::new(1, e.to_string()))?;
        let prev = report_path.with_extension("prev.md");
        if fs::read(&prev).ok().as_deref() != Some(old.as_slice()) {
            atomic_write(&prev, &old)?;
        }
    }
    let bin = resolve_bin(&agent_bin())?;
    let log_path = paths.logs().join(format!("{}.log", rec.family));
    let out = OpenOptions::new().create(true).append(true).open(&log_path)
        .map_err(|e| OrdoError::new(1, format!("cannot open {}: {}", log_path.display(), e)))?;
    let err = out.try_clone().map_err(|e| OrdoError::new(1, e.to_string()))?;
    let stdin = File::open(&brief_path).map_err(|e| OrdoError::new(1, e.to_string()))?;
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

pub fn take_one_promotion(paths: &OrdoPaths, reg: &mut Registry) -> Result<Option<PendingLaunch>, OrdoError> {
    let keys: Vec<String> = reg.keys().cloned().collect();
    for key in keys {
        let pending = reg.get(&key).and_then(|r| r.pending.clone()).filter(|p| !p.is_empty());
        let Some(pending) = pending else { continue };
        if reg.get(&key).is_some_and(|r| registry::is_busy(r, &key)) {
            continue;
        }
        let body = match fs::read_to_string(&pending) {
            Ok(b) => b,
            Err(_) => {
                if let Some(rec) = reg.get_mut(&key) {
                    rec.pending = None;
                    registry::touch(rec);
                }
                continue;
            }
        };
        let role = reg.get(&key).map(|r| r.role.as_str()).unwrap_or("");
        if brief::validate(&body, role).is_err() {
            if let Some(rec) = reg.get_mut(&key) {
                rec.pending = None;
                registry::touch(rec);
            }
            continue;
        }
        let rec = reg.get_mut(&key).ok_or_else(|| OrdoError::new(1, format!("no such slug: {}", key)))?;
        rec.status = "working".into();
        rec.stage = "working".into();
        rec.brief = Some(paths.briefs().join(format!("{}.md", rec.family)).to_string_lossy().into_owned());
        registry::touch(rec);
        let mut launch_rec = rec.clone();
        launch_rec.pending = None;
        return Ok(Some(PendingLaunch { key, rec: launch_rec, body, pending }));
    }
    Ok(None)
}

pub fn launch_promotion(paths: &OrdoPaths, promo: PendingLaunch) -> Result<(), OrdoError> {
    let pid = match spawn_agent(paths, &promo.rec, &promo.body) {
        Ok(pid) => pid,
        Err(e) => {
            let _ = lock::with_registry(paths, |reg| {
                if let Some(rec) = reg.get_mut(&promo.key) {
                    if rec.status == "working" && rec.pid.is_none() {
                        rec.status = "idle".into();
                        rec.stage = "idle".into();
                        registry::touch(rec);
                    }
                }
                Ok(())
            });
            return Err(e);
        }
    };
    lock::with_registry(paths, |reg| {
        if let Some(rec) = reg.get_mut(&promo.key) {
            if rec.status == "working" && rec.pid.is_none() {
                rec.pid = Some(pid);
                if rec.pending.as_deref() == Some(promo.pending.as_str()) {
                    rec.pending = None;
                }
                registry::touch(rec);
            }
        }
        Ok(())
    })?;
    println!("promoted: {} pid {}", promo.key, pid);
    Ok(())
}

pub fn promote_all(paths: &OrdoPaths) -> Result<(), OrdoError> {
    loop {
        let promo = lock::with_registry(paths, |reg| take_one_promotion(paths, reg))?;
        let Some(promo) = promo else { break };
        launch_promotion(paths, promo)?;
    }
    Ok(())
}
