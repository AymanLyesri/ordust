use super::paths::{OrdoError, OrdoPaths};
use crate::state::{agent_run_alive, save_state};
use crate::types::State;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

fn read_state(state_dir: &Path) -> State {
    fs::read_to_string(state_dir.join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<State>(&raw).ok())
        .unwrap_or_default()
}

pub fn wait_for_pid_exit(pid: Option<u32>, family: &str) -> bool {
    let Some(pid) = pid else { return true };
    let until = Instant::now() + Duration::from_millis(400);
    while super::registry::pid_matches(pid, family) {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

pub fn remove_family(paths: &OrdoPaths, family: &str) -> Result<usize, OrdoError> {
    let lock = fs::OpenOptions::new().create(true).write(true)
        .open(paths.state_dir.join("state.json.lock"))
        .map_err(|e| OrdoError::new(1, format!("cannot lock state: {}", e)))?;
    lock.lock().map_err(|e| OrdoError::new(1, format!("cannot lock state: {}", e)))?;
    let mut state = read_state(&paths.state_dir);
    let before = state.agents.len();
    state.agents.retain(|a| a.name != family || agent_run_alive(a));
    let removed = before - state.agents.len();
    if removed > 0 {
        save_state(&paths.state_dir, &state).map_err(|e| OrdoError::new(1, e))?;
    }
    let _ = lock.unlock();
    Ok(removed)
}
