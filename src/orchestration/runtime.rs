use crate::state::{agent_ref, load_state, migrate_generations, new_agent, resolve_ref, save_state};
use crate::types::{Agent, State};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PAUSED: &str = "paused by user";

#[derive(Debug)]
pub struct OrdoError {
    pub code: i32,
    pub message: String,
}

impl OrdoError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl fmt::Display for OrdoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for OrdoError {}

impl From<String> for OrdoError {
    fn from(message: String) -> Self {
        OrdoError::new(1, message)
    }
}

fn err(msg: impl Into<String>) -> OrdoError {
    OrdoError::new(1, msg)
}

pub fn logs_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("ordo").join("logs")
}

pub fn paused_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("ordo").join("paused")
}

fn pause_path(state_dir: &Path, agent_id: &str) -> PathBuf {
    paused_dir(state_dir).join(format!("{}.flag", safe_id(agent_id)))
}

fn safe_id(raw: &str) -> String {
    raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

pub fn set_pause_flag(state_dir: &Path, agent_id: &str) -> Result<(), OrdoError> {
    let dir = paused_dir(state_dir);
    fs::create_dir_all(&dir).map_err(|e| err(format!("cannot create {}: {}", dir.display(), e)))?;
    let path = pause_path(state_dir, agent_id);
    let mut f = OpenOptions::new().create(true).write(true).truncate(true).open(&path)
        .map_err(|e| err(format!("cannot write {}: {}", path.display(), e)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    }
    f.write_all(agent_id.as_bytes()).map_err(|e| err(format!("cannot write {}: {}", path.display(), e)))
}

pub fn clear_pause_flag(state_dir: &Path, agent_id: &str) {
    let _ = fs::remove_file(pause_path(state_dir, agent_id));
}

pub fn is_paused(state_dir: &Path, agent_id: &str) -> bool {
    pause_path(state_dir, agent_id).exists()
}

pub fn with_state<T>(state_dir: &Path, f: impl FnOnce(&mut State) -> Result<T, OrdoError>) -> Result<T, OrdoError> {
    fs::create_dir_all(state_dir).map_err(|e| err(format!("cannot create {}: {}", state_dir.display(), e)))?;
    let lock = OpenOptions::new().create(true).write(true).open(state_dir.join("state.json.lock"))
        .map_err(|e| err(format!("cannot lock state: {}", e)))?;
    lock.lock().map_err(|e| err(format!("cannot lock state: {}", e)))?;
    let mut state = load_state(state_dir).map_err(err)?;
    migrate_generations(&mut state);
    let out = f(&mut state);
    if out.is_ok() {
        save_state(state_dir, &state).map_err(err)?;
    }
    let _ = lock.unlock();
    out
}

fn proc_cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    let args: Vec<String> = raw.split(|b| *b == 0)
        .filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    (!args.is_empty()).then_some(args)
}

pub fn pid_alive(pid: u32) -> bool {
    proc_cmdline(pid).is_some()
}

pub fn pid_matches(pid: u32, agent: &Agent, state_dir: &Path) -> bool {
    let Some(args) = proc_cmdline(pid) else { return false };
    let target_dir = fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
    let target_s = target_dir.to_string_lossy().into_owned();
    let mut i = 0;
    let mut run = false;
    let mut id = false;
    let mut name = false;
    let mut dir = false;
    while i < args.len() {
        let arg = args[i].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (arg, None),
        };
        match flag {
            "run" => run = true,
            "--agent-id" => {
                id = inline.or_else(|| args.get(i + 1).map(String::as_str)) == Some(agent.id.as_str());
                if inline.is_none() { i += 1; }
            }
            "--name" => {
                name = inline.or_else(|| args.get(i + 1).map(String::as_str)) == Some(agent.name.as_str());
                if inline.is_none() { i += 1; }
            }
            "--state-dir" => {
                let val = inline.or_else(|| args.get(i + 1).map(String::as_str)).unwrap_or("");
                dir = fs::canonicalize(val).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| val.to_string()) == target_s;
                if inline.is_none() { i += 1; }
            }
            _ => {}
        }
        i += 1;
    }
    run && id && name && dir
}

pub fn is_busy(agent: &Agent, state_dir: &Path) -> bool {
    matches!(agent.status.as_str(), "working" | "blocked")
        || agent.pid.is_some_and(|pid| pid_matches(pid, agent, state_dir))
}

fn validate_name(name: &str) -> Result<(), OrdoError> {
    let valid = !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name.as_bytes()[0].is_ascii_lowercase()
        && !name.ends_with('-')
        && !name.contains("--");
    if !valid {
        return Err(OrdoError::new(2, format!("refusing: invalid name {:?}: expected [a-z][a-z0-9-]*", name)));
    }
    Ok(())
}

fn ancestor_or_self(state: &State, actor_id: &str, target_id: &str) -> bool {
    let mut cur = Some(target_id);
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = cur {
        if id == actor_id { return true; }
        if !seen.insert(id) { return false; }
        cur = state.agents.iter().find(|a| a.id == id).and_then(|a| a.parent_id.as_deref());
    }
    false
}

fn descendants(state: &State, root: &str) -> Vec<String> {
    let mut out = vec![root.to_string()];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i].clone();
        for a in &state.agents {
            if a.parent_id.as_deref() == Some(&parent) && !out.contains(&a.id) {
                out.push(a.id.clone());
            }
        }
        i += 1;
    }
    out
}

fn depth_of(state: &State, agent: &Agent) -> usize {
    let mut depth = 0;
    let mut cur = agent.parent_id.as_deref();
    while let Some(id) = cur {
        depth += 1;
        if depth > crate::MAX_DEPTH + 1 { break; }
        cur = state.agents.iter().find(|a| a.id == id).and_then(|a| a.parent_id.as_deref());
    }
    depth
}

pub fn spawn_agent(
    state_dir: &Path,
    actor_ref: &str,
    name: &str,
    profile: &str,
    cwd: Option<&Path>,
) -> Result<Agent, OrdoError> {
    validate_name(name)?;
    if !crate::profiles::is_known_profile(profile) {
        return Err(OrdoError::new(2, format!("refusing: unknown profile {:?}", profile)));
    }
    let resolved_cwd = match cwd {
        Some(raw) => Some(fs::canonicalize(raw)
            .map_err(|e| err(format!("refusing: --cwd {}: {}", raw.display(), e)))?),
        None => None,
    };
    with_state(state_dir, |state| {
        let actor = resolve_ref(state, actor_ref)?.clone();
        let allowed = crate::profiles::resolve_child_profile(
            &actor.profile, Path::new(&actor.cwd), Some(profile), name).map_err(err)?;
        let children = state.agents.iter().filter(|a| a.parent_id.as_deref() == Some(&actor.id)).count();
        if children >= crate::MAX_CHILDREN {
            return Err(err(format!("refusing: max children ({}) exceeded for {}", crate::MAX_CHILDREN, agent_ref(&actor))));
        }
        if depth_of(state, &actor) >= crate::MAX_DEPTH {
            return Err(err(format!("refusing: max depth ({}) exceeded", crate::MAX_DEPTH)));
        }
        let cwd = resolved_cwd.unwrap_or_else(|| PathBuf::from(&actor.cwd));
        let mut child = new_agent(state, Some(actor.id.clone()), name, &actor.workspace, &cwd, state_dir);
        child.profile = allowed;
        child.status = "idle".into();
        child.parent_notified = true;
        state.agents.push(child.clone());
        Ok(child)
    })
}

fn launch_run(state_dir: &Path, agent: &Agent, prompt: &str) -> Result<u32, OrdoError> {
    let bin = std::env::var("ORDUST_ORDO_AGENT_BIN").ok().or_else(|| {
        let exe = std::env::current_exe().ok()?;
        if exe.file_name().and_then(|n| n.to_str()) == Some("ordo") {
            let sibling = exe.with_file_name("ordust");
            if sibling.exists() { return Some(sibling.to_string_lossy().into_owned()); }
        }
        None
    }).unwrap_or_else(|| std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "ordust".into()));
    let cwd = fs::canonicalize(&agent.cwd)
        .map_err(|e| err(format!("cannot use cwd {}: {}", agent.cwd, e)))?;
    if !cwd.is_dir() {
        return Err(err(format!("cannot use cwd {}: not a directory", agent.cwd)));
    }
    let dir = logs_dir(state_dir);
    fs::create_dir_all(&dir).map_err(|e| err(format!("cannot create {}: {}", dir.display(), e)))?;
    let log_path = dir.join(format!("{}.log", safe_id(&agent_ref(agent))));
    let log = OpenOptions::new().create(true).append(true).open(&log_path)
        .map_err(|e| err(format!("cannot open {}: {}", log_path.display(), e)))?;
    let err_log = log.try_clone().map_err(|e| err(e.to_string()))?;
    let mut cmd = Command::new(&bin);
    cmd.args(["run", "--name", &agent.name, "--profile", &agent.profile,
        "--agent-id", &agent.id, "--state-dir", &state_dir.to_string_lossy()])
        .current_dir(&cwd)
        .env("ORDUST_STATE_DIR", state_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err_log));
    if let Some(parent) = agent.parent_id.as_deref().filter(|s| !s.is_empty()) {
        cmd.env("ORDUST_PARENT_ID", parent);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| err(format!("cannot spawn {}: {}", bin, e)))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let pid = child.id();
    std::thread::spawn(move || { let _ = child.wait(); });
    let _ = with_state(state_dir, |state| {
        if let Some(cur) = state.agents.iter_mut().find(|a| a.id == agent.id) {
            cur.pid = Some(pid);
        }
        Ok(())
    });
    Ok(pid)
}

fn rollback_launch(state_dir: &Path, agent_id: &str, prior_status: &str, prompt: String) {
    let _ = with_state(state_dir, |state| {
        if let Some(cur) = state.agents.iter_mut().find(|a| a.id == agent_id) {
            cur.status = prior_status.to_string();
            cur.queue.insert(0, prompt);
        }
        Ok(())
    });
}

pub fn take_queued(state_dir: &Path, agent_id: &str) -> Option<String> {
    if is_paused(state_dir, agent_id) {
        return None;
    }
    with_state(state_dir, |state| {
        if let Some(agent) = state.agents.iter_mut().find(|a| a.id == agent_id) {
            if !is_paused(state_dir, agent_id) && !agent.queue.is_empty() {
                return Ok(Some(agent.queue.remove(0)));
            }
        }
        Ok(None)
    }).ok().flatten()
}

pub fn promote_queued(state_dir: &Path, target_id: Option<&str>) -> Result<usize, OrdoError> {
    let candidates = with_state(state_dir, |state| {
        let mut out = Vec::new();
        for agent in &mut state.agents {
            if target_id.is_some_and(|id| id != agent.id)
                || is_paused(state_dir, &agent.id) || is_busy(agent, state_dir) || agent.queue.is_empty() {
                continue;
            }
            let prior = agent.status.clone();
            let prompt = agent.queue.remove(0);
            agent.status = "working".into();
            agent.pending_question = None;
            agent.pending_options.clear();
            agent.pending_approval = None;
            out.push((agent.clone(), prompt, prior));
        }
        Ok(out)
    })?;
    let mut count = 0;
    for (agent, prompt, prior) in candidates {
        match launch_run(state_dir, &agent, &prompt) {
            Ok(_) => count += 1,
            Err(e) => {
                rollback_launch(state_dir, &agent.id, &prior, prompt);
                return Err(e);
            }
        }
    }
    Ok(count)
}

pub fn message(state_dir: &Path, actor_ref: &str, target_ref: &str, text: &str) -> Result<String, OrdoError> {
    if text.trim().is_empty() {
        return Err(OrdoError::new(2, "refusing: empty message"));
    }
    let outcome = with_state(state_dir, |state| {
        let actor = resolve_ref(state, actor_ref)?.clone();
        let target = resolve_ref(state, target_ref)?.clone();
        if !ancestor_or_self(state, &actor.id, &target.id) {
            return Err(err(format!("refusing: {} cannot message {} (not self or descendant)", agent_ref(&actor), agent_ref(&target))));
        }
        let started = {
            let cur = state.agents.iter_mut().find(|a| a.id == target.id)
                .ok_or_else(|| err(format!("no such agent: {}", target_ref)))?;
            cur.queue.push(text.to_string());
            if is_paused(state_dir, &cur.id) || matches!(cur.status.as_str(), "paused") || is_busy(cur, state_dir) {
                return Ok(None);
            }
            let prior = cur.status.clone();
            let prompt = cur.queue.remove(0);
            cur.status = "working".into();
            cur.pending_question = None;
            cur.pending_options.clear();
            cur.pending_approval = None;
            Some((cur.clone(), prompt, prior))
        };
        Ok(started)
    })?;
    match outcome {
        None => Ok(format!("queued: {}", target_ref)),
        Some((agent, prompt, prior)) => match launch_run(state_dir, &agent, &prompt) {
            Ok(pid) => Ok(format!("started: {} pid {}", agent_ref(&agent), pid)),
            Err(e) => {
                rollback_launch(state_dir, &agent.id, &prior, prompt);
                Err(e)
            }
        }
    }
}

pub fn pause(state_dir: &Path, actor_ref: &str, target_ref: &str) -> Result<String, OrdoError> {
    with_state(state_dir, |state| {
        let actor = resolve_ref(state, actor_ref)?.clone();
        let target = resolve_ref(state, target_ref)?.clone();
        if !ancestor_or_self(state, &actor.id, &target.id) {
            return Err(err(format!("refusing: {} cannot pause {}", agent_ref(&actor), agent_ref(&target))));
        }
        set_pause_flag(state_dir, &target.id)?;
        let cur = state.agents.iter_mut().find(|a| a.id == target.id).unwrap();
        cur.status = "paused".into();
        cur.pending_question = None;
        cur.pending_options.clear();
        cur.pending_approval = None;
        Ok(format!("paused: {}", agent_ref(&cur)))
    })
}

pub fn resume(state_dir: &Path, actor_ref: &str, target_ref: &str) -> Result<String, OrdoError> {
    let target_id = with_state(state_dir, |state| {
        let actor = resolve_ref(state, actor_ref)?.clone();
        let target = resolve_ref(state, target_ref)?.clone();
        if !ancestor_or_self(state, &actor.id, &target.id) {
            return Err(err(format!("refusing: {} cannot resume {}", agent_ref(&actor), agent_ref(&target))));
        }
        clear_pause_flag(state_dir, &target.id);
        Ok(target.id.clone())
    })?;
    match promote_queued(state_dir, Some(&target_id)) {
        Ok(promoted) => {
            if promoted == 0 {
                with_state(state_dir, |state| {
                    if let Some(cur) = state.agents.iter_mut().find(|a| a.id == target_id) {
                        if !is_busy(cur, state_dir) {
                            cur.status = "idle".into();
                        }
                    }
                    Ok(())
                })?;
            }
            if promoted > 0 {
                Ok(format!("resumed: {} ({} queued started)", target_ref, promoted))
            } else {
                Ok(format!("resumed: {}", target_ref))
            }
        }
        Err(e) => {
            set_pause_flag(state_dir, &target_id)?;
            Err(e)
        }
    }
}

fn kill_verified(state_dir: &Path, agent: &Agent) -> Result<(), OrdoError> {
    let Some(pid) = agent.pid.filter(|pid| pid_matches(*pid, agent, state_dir)) else { return Ok(()) };
    #[cfg(unix)]
    {
        let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    }
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        if !pid_matches(pid, agent, state_dir) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(20));
    }
    if pid_matches(pid, agent, state_dir) {
        #[cfg(unix)]
        {
            let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
        }
    }
    Ok(())
}

pub fn retire(state_dir: &Path, actor_ref: &str, target_ref: &str, recursive: bool) -> Result<String, OrdoError> {
    let plan = with_state(state_dir, |state| {
        let actor = resolve_ref(state, actor_ref)?.clone();
        let target = resolve_ref(state, target_ref)?.clone();
        if !ancestor_or_self(state, &actor.id, &target.id) {
            return Err(err(format!("refusing: {} cannot retire {}", agent_ref(&actor), agent_ref(&target))));
        }
        let tree = descendants(state, &target.id);
        let extra: Vec<String> = tree.iter().filter(|id| *id != &target.id)
            .filter_map(|id| state.agents.iter().find(|a| a.id == *id))
            .map(agent_ref).collect();
        if !extra.is_empty() && !recursive {
            return Err(err(format!("refusing: {} has descendants [{}]; pass --recursive", agent_ref(&target), extra.join(", "))));
        }
        let mut ordered = Vec::new();
        for id in tree.iter().rev() {
            if let Some(a) = state.agents.iter().find(|a| a.id == *id) {
                ordered.push(a.clone());
            }
        }
        Ok(ordered)
    })?;
    for agent in &plan {
        kill_verified(state_dir, agent)?;
        clear_pause_flag(state_dir, &agent.id);
    }
    with_state(state_dir, |state| {
        for agent in &plan {
            state.agents.retain(|a| a.id != agent.id);
        }
        Ok(())
    })?;
    Ok(format!("retired: {}", target_ref))
}
