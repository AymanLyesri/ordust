use super::paths::{atomic_write, iso, OrdoError, OrdoPaths};
use crate::profiles;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ROLES: &[&str] = profiles::KNOWN_PROFILES;
pub const MAX_TIMEOUT_S: u64 = 3600;

pub type Registry = BTreeMap<String, Record>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Record {
    pub family: String,
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub slug: String,
    pub status: String,
    pub stage: String,
    pub workspace: String,
    pub worktree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance_timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<String>,
}

pub fn validate_role(role: &str) -> Result<(), OrdoError> {
    if !profiles::is_known_profile(role) {
        return Err(OrdoError::new(2, format!(
            "refusing: unknown role {:?}; known roles: {}", role, ROLES.join(", "))));
    }
    Ok(())
}

pub fn validate_slug(slug: &str) -> Result<(), OrdoError> {
    let valid = !slug.is_empty()
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && slug.as_bytes()[0] != b'-'
        && !slug.ends_with('-')
        && !slug.contains("--");
    if !valid {
        return Err(OrdoError::new(2, format!(
            "refusing: invalid slug {:?}: must match ^[a-z0-9][a-z0-9-]*$", slug)));
    }
    Ok(())
}

pub fn family(role: &str, slug: &str) -> String {
    format!("{}-{}", role, slug)
}

pub fn load(paths: &OrdoPaths) -> Result<Registry, OrdoError> {
    let path = paths.registry();
    match fs::read_to_string(&path) {
        Ok(raw) if raw.trim().is_empty() => Ok(Registry::new()),
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|e| OrdoError::new(1, format!("registry unreadable: {}: {}", path.display(), e))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registry::new()),
        Err(e) => Err(OrdoError::new(1, format!("cannot read {}: {}", path.display(), e))),
    }
}

pub fn save(paths: &OrdoPaths, reg: &Registry) -> Result<(), OrdoError> {
    let data = serde_json::to_string_pretty(reg)
        .map_err(|e| OrdoError::new(1, format!("serialize registry: {}", e)))?;
    atomic_write(&paths.registry(), format!("{}\n", data).as_bytes())
}

pub fn find_key(reg: &Registry, slug: &str) -> Option<String> {
    if reg.contains_key(slug) {
        return Some(slug.to_string());
    }
    if let Some((key, _)) = reg.iter().find(|(_, r)| r.slug == slug || r.family == slug) {
        return Some(key.clone());
    }
    let prefix = format!("{}-", slug);
    reg.keys().find(|k| k.starts_with(&prefix)).cloned()
}

pub fn get_record(paths: &OrdoPaths, slug: &str) -> Result<(String, Record), OrdoError> {
    validate_slug(slug)?;
    let reg = refresh(paths)?;
    let key = find_key(&reg, slug)
        .ok_or_else(|| OrdoError::new(1, format!("no such slug: {}", slug)))?;
    Ok((key.clone(), reg[&key].clone()))
}

#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if let Ok(raw) = fs::read_to_string(format!("/proc/{}/stat", pid)) {
        if let Some(rest) = raw.rsplit_once(')').map(|(_, r)| r) {
            if let Some(state) = rest.split_whitespace().next() {
                return state != "Z" && state != "X";
            }
        }
        return false;
    }
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid as i32, 0) == 0 }
}

#[cfg(not(unix))]
pub fn pid_alive(_pid: u32) -> bool {
    false
}

pub fn cmdline_matches(args: &[String], family: &str) -> bool {
    let role = family.split_once('-').map(|(r, _)| r).unwrap_or("");
    let mut run = false;
    let mut name = false;
    let mut profile = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "run" {
            run = true;
        } else if let Some(val) = arg.strip_prefix("--name=") {
            name = val == family;
        } else if arg == "--name" {
            name = args.get(i + 1).map(String::as_str) == Some(family);
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--profile=") {
            profile = !role.is_empty() && val == role;
        } else if arg == "--profile" {
            profile = !role.is_empty() && args.get(i + 1).map(String::as_str) == Some(role);
            i += 1;
        }
        i += 1;
    }
    run && name && (role.is_empty() || profile)
}

pub fn pid_matches(pid: u32, family: &str) -> bool {
    if !pid_alive(pid) {
        return false;
    }
    #[cfg(unix)]
    {
        let cmdline = fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default();
        let args: Vec<String> = cmdline.split(|&b| b == 0).filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        return cmdline_matches(&args, family);
    }
    #[cfg(not(unix))]
    {
        let _ = family;
        false
    }
}

pub fn is_busy(rec: &Record) -> bool {
    rec.pid.is_some_and(pid_alive) || rec.status == "working" || rec.status == "blocked"
}

pub fn refresh(paths: &OrdoPaths) -> Result<Registry, OrdoError> {
    let mut reg = load(paths)?;
    let mut dirty = false;
    for rec in reg.values_mut() {
        if rec.pid.is_some_and(|pid| !pid_alive(pid)) {
            rec.pid = None;
            if rec.status == "working" || rec.status == "blocked" {
                rec.status = "idle".into();
                dirty = true;
            }
        }
    }
    if dirty {
        save(paths, &reg)?;
    }
    Ok(reg)
}

pub fn git_output(dir: &str, args: &[&str]) -> Option<String> {
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return None;
    }
    Command::new("git").args(args).current_dir(dir).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn git_head(dir: &str) -> Option<String> {
    git_output(dir, &["rev-parse", "HEAD"]).filter(|s| !s.is_empty())
}

pub fn git_tree(dir: &str) -> Option<String> {
    git_output(dir, &["rev-parse", "HEAD^{tree}"]).filter(|s| !s.is_empty())
}

pub fn git_dirty(dir: &str) -> bool {
    git_output(dir, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty())
}

pub fn worktree_arg(paths: &OrdoPaths, raw: Option<&str>) -> Result<String, OrdoError> {
    match raw {
        Some(v) => {
            let p = PathBuf::from(v);
            let full = if p.is_absolute() { p } else { paths.state_dir.join(p) };
            if !full.is_dir() {
                return Err(OrdoError::new(1, format!("refusing: worktree does not exist: {}", v)));
            }
            Ok(full.to_string_lossy().into_owned())
        }
        None => Ok(std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?
            .to_string_lossy().into_owned()),
    }
}

pub fn touch(rec: &mut Record) {
    rec.updated = iso();
    if rec.created.is_empty() {
        rec.created = rec.updated.clone();
    }
    if rec.name.is_empty() {
        rec.name = rec.family.clone();
    }
}
