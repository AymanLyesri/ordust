use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

pub const RELOAD_OP: &str = "reload";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BinaryStamp {
    pub modified: u64,
    pub size: u64,
}

pub fn cargo_bin() -> String {
    std::env::var("ORDUST_CARGO_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "cargo".into())
}

pub fn source_dir() -> PathBuf {
    std::env::var("ORDUST_SOURCE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

pub fn cargo_args(debug: bool) -> Vec<&'static str> {
    if debug { vec!["build"] } else { vec!["build", "--release"] }
}

pub fn cargo_command(debug: bool, bin: Option<&str>, source: Option<&Path>) -> Command {
    let default_bin = cargo_bin();
    let default_source = source_dir();
    let mut cmd = Command::new(bin.unwrap_or(default_bin.as_str()));
    cmd.args(cargo_args(debug));
    cmd.current_dir(source.unwrap_or(default_source.as_path()));
    cmd
}

pub fn run_rebuild(debug: bool) -> Result<(), String> {
    let mut cmd = cargo_command(debug, None, None);
    let bin = cmd.get_program().to_string_lossy().into_owned();
    let dir = cmd.get_current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    println!("rebuilding ordust ({}) in {}", if debug { "debug" } else { "release" }, dir);
    let status = cmd.status().map_err(|e| format!("cannot run {}: {}", bin, e))?;
    if !status.success() {
        return Err(format!("rebuild failed: {} exited with {}", bin, status));
    }
    println!("rebuild ok ({})", if debug { "debug" } else { "release" });
    Ok(())
}

pub fn watched_binary_from(
    current_exe: Option<&Path>,
    override_bin: Option<&str>,
    source: Option<&Path>,
) -> PathBuf {
    if let Some(bin) = override_bin.filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(bin);
    }
    let default_source = source_dir();
    let release = source.unwrap_or(default_source.as_path()).join("target/release/ordust");
    if let Some(exe) = current_exe {
        if let (Ok(current), Ok(expected)) = (fs::canonicalize(exe), fs::canonicalize(&release)) {
            if current == expected {
                return exe.to_path_buf();
            }
        }
    }
    release
}

pub fn watched_binary() -> PathBuf {
    let override_bin = std::env::var("ORDUST_RELOAD_BIN").ok();
    let exe = std::env::current_exe().ok();
    watched_binary_from(exe.as_deref(), override_bin.as_deref(), None)
}

pub fn binary_stamp(path: &Path) -> Option<BinaryStamp> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    Some(BinaryStamp { modified, size: meta.len() })
}

pub fn watcher_poll(path: &Path, baseline: &mut Option<BinaryStamp>) -> bool {
    let now = binary_stamp(path);
    let changed = match (*baseline, now) {
        (None, None) => false,
        (None, Some(_)) => true,
        (Some(_), None) => true,
        (Some(before), Some(after)) => before != after,
    };
    let _ = std::mem::replace(baseline, now);
    changed
}

pub fn start_watcher(flag: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let path = watched_binary();
        let mut baseline = binary_stamp(&path);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if watcher_poll(&path, &mut baseline) {
                flag.store(true, Ordering::SeqCst);
            }
        }
    });
}

pub fn should_reexec(force: bool, pending: bool, active: bool, queued: bool) -> bool {
    (force || pending) && (force || (!active && !queued))
}

pub fn reload_decision(force: bool, active: bool, queued: bool) -> Value {
    let immediate = should_reexec(force, true, active, queued);
    let status = if immediate { "reload scheduled immediately" } else { "reload scheduled when idle" };
    json!({
        "scheduled": true,
        "pending": true,
        "immediate": immediate,
        "force": force,
        "status": status,
    })
}

pub fn reexec_command(exe: &Path, args: &[OsString], cwd: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    cmd.current_dir(cwd);
    cmd.process_group(0);
    cmd
}

pub fn request_reload(state_dir: &Path, force: bool) -> Result<Value, String> {
    crate::control::request(state_dir, RELOAD_OP, json!({"force": force}))
}

pub fn reexec_gui(
    state_dir: &Path,
    state: &crate::State,
    reload_bin: Option<&Path>,
) -> Result<(), String> {
    crate::save_state(state_dir, state)?;
    crate::control::cleanup(state_dir);
    let _ = fs::remove_file(crate::control::socket_path(state_dir));
    let exe = reload_bin.map(Path::to_path_buf).unwrap_or_else(watched_binary);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| source_dir());
    reexec_command(&exe, &args, &cwd)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot re-exec {}: {}", exe.display(), e))
}
