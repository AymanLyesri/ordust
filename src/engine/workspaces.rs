use crate::{create_workspace, load_state, save_state, Agent, Config, Engine, State};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn rename_in_state(state: &mut State, workspace_id: &str, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("workspace name must not be empty".into());
    }
    let ws = state.workspaces.iter_mut().find(|w| w.id == workspace_id)
        .ok_or_else(|| format!("unknown workspace {}", workspace_id))?;
    ws.name = name.to_string();
    Ok(name.to_string())
}

pub fn rename_workspace(state_dir: &Path, workspace_id: &str, name: &str) -> Result<String, String> {
    let mut state = load_state(state_dir)?;
    let out = rename_in_state(&mut state, workspace_id, name)?;
    save_state(state_dir, &state)?;
    Ok(out)
}

pub fn remove_workspace(engine: &Engine, workspace_id: &str) -> Result<(), String> {
    let ids = {
        let state = engine.rt.state.lock().unwrap();
        if !state.workspaces.iter().any(|w| w.id == workspace_id) {
            return Err(format!("unknown workspace {}", workspace_id));
        }
        state.agents.iter().filter(|a| a.workspace == workspace_id)
            .map(|a| a.id.clone()).collect::<Vec<_>>()
    };
    for id in ids {
        engine.remove(&id)?;
    }
    let mut state = engine.rt.state.lock().unwrap();
    state.workspaces.retain(|w| w.id != workspace_id);
    save_state(&engine.rt.state_dir, &state)
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && !branch.starts_with('-')
        && !branch.contains('/')
        && !branch.contains('\\')
        && !branch.contains("..")
        && !branch.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub(super) fn worktree_target(config: &Config, repo: &str, branch: &str) -> Result<PathBuf, String> {
    let repo = repo.trim();
    let branch = branch.trim();
    if repo.is_empty() || !Path::new(repo).is_dir() {
        return Err(format!("not a directory: {}", repo));
    }
    if !valid_branch(branch) {
        return Err(format!("invalid branch name: {}", branch));
    }
    let inside = Command::new("git").args(["-C", repo, "rev-parse", "--is-inside-work-tree"]).output()
        .map_err(|e| format!("cannot run git: {}", e))?;
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Err(format!("not a git repository: {}", repo));
    }
    let root: PathBuf = if config.worktree_root.as_os_str().is_empty() {
        PathBuf::from(".").join(".worktrees")
    } else {
        config.worktree_root.clone()
    };
    fs::create_dir_all(&root).map_err(|e| format!("cannot create worktree root {}: {}", root.display(), e))?;
    let target = root.join(branch);
    let output = Command::new("git")
        .args(["-C", repo, "worktree", "add", "-b", branch])
        .arg(&target)
        .output()
        .map_err(|e| format!("cannot run git worktree add: {}", e))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let err = if err.trim().is_empty() { String::from_utf8_lossy(&output.stdout) } else { err };
        return Err(format!("git worktree add failed: {}", err.trim()));
    }
    Ok(target)
}

pub fn create_worktree_workspace(
    state_dir: &Path,
    config: &Config,
    repo: &str,
    branch: &str,
) -> Result<Agent, String> {
    let target = worktree_target(config, repo, branch)?;
    let mut state = load_state(state_dir)?;
    create_workspace(state_dir, &mut state, &target)
}

#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        cmd.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn detach(_cmd: &mut Command) {}

fn editor_candidates(config: &Config) -> Vec<String> {
    if let Some(custom) = config.editor_cmd.as_deref().filter(|s| !s.trim().is_empty()) {
        return vec![custom.to_string()];
    }
    if let Ok(env_editor) = std::env::var("EDITOR") {
        if !env_editor.trim().is_empty() {
            return vec![env_editor];
        }
    }
    vec!["zed".into(), "code".into()]
}

pub fn open_workspace_editor(config: &Config, path: &str) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err("workspace path is empty".into());
    }
    let mut last = "no editor command found".to_string();
    for candidate in editor_candidates(config) {
        let mut parts = candidate.split_whitespace();
        let Some(program) = parts.next() else { continue };
        let mut cmd = Command::new(program);
        cmd.args(parts).arg(path);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        detach(&mut cmd);
        match cmd.spawn() {
            Ok(_) => return Ok(program.to_string()),
            Err(e) => last = format!("cannot launch {}: {}", program, e),
        }
    }
    Err(last)
}
