use super::paths::{atomic_write, OrdoError, OrdoPaths};
use super::registry::{self, Registry};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::os::unix::fs::PermissionsExt;
use serde_json::Value;

fn acquire(paths: &OrdoPaths, name: &str) -> Result<std::fs::File, OrdoError> {
    paths.ensure()?;
    let path = paths.root.join(name);
    let file = OpenOptions::new().create(true).read(true).write(true).open(&path)
        .map_err(|e| OrdoError::new(1, format!("cannot open {}: {}", path.display(), e)))?;
    let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    file.lock().map_err(|e| OrdoError::new(1, format!("cannot lock {}: {}", path.display(), e)))?;
    Ok(file)
}

pub fn with_lock<T>(paths: &OrdoPaths, f: impl FnOnce() -> Result<T, OrdoError>) -> Result<T, OrdoError> {
    let file = acquire(paths, "ordo.lock")?;
    let out = f();
    let _ = file.unlock();
    out
}

pub fn with_commit_lock<T>(paths: &OrdoPaths, f: impl FnOnce() -> Result<T, OrdoError>) -> Result<T, OrdoError> {
    let file = acquire(paths, "land.lock")?;
    let out = f();
    let _ = file.unlock();
    out
}

pub fn load_refreshed(paths: &OrdoPaths) -> Result<(Registry, bool), OrdoError> {
    let mut reg = registry::load(paths)?;
    let dirty = registry::refresh_in(&mut reg);
    Ok((reg, dirty))
}

pub fn with_registry<T>(paths: &OrdoPaths, f: impl FnOnce(&mut Registry) -> Result<T, OrdoError>) -> Result<T, OrdoError> {
    with_lock(paths, || {
        let (mut reg, dirty) = load_refreshed(paths)?;
        if dirty {
            registry::save(paths, &reg)?;
        }
        let out = f(&mut reg)?;
        registry::save(paths, &reg)?;
        Ok(out)
    })
}

pub fn load_cache(paths: &OrdoPaths) -> BTreeMap<String, Value> {
    std::fs::read_to_string(paths.cache()).ok()
        .and_then(|raw| serde_json::from_str::<BTreeMap<String, Value>>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_cache(paths: &OrdoPaths, cache: &BTreeMap<String, Value>) -> Result<(), OrdoError> {
    let data = serde_json::to_string_pretty(cache)
        .map_err(|e| OrdoError::new(1, format!("serialize verify cache: {}", e)))?;
    atomic_write(&paths.cache(), format!("{}\n", data).as_bytes())
}

pub fn with_cache<T>(paths: &OrdoPaths, f: impl FnOnce(&mut BTreeMap<String, Value>) -> Result<T, OrdoError>) -> Result<T, OrdoError> {
    with_lock(paths, || {
        let mut cache = load_cache(paths);
        let out = f(&mut cache)?;
        save_cache(paths, &cache)?;
        Ok(out)
    })
}
