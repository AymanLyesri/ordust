use super::Engine;
use crate::tools::terminate_child;
use crate::types::{EngineEvent, VerifyCacheEntry, VerifyResult, Workspace};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const OUTPUT_LIMIT: usize = 4096;

fn cache_path(state_dir: &Path) -> PathBuf {
    state_dir.join("verify-cache.json")
}

fn load_cache(state_dir: &Path) -> HashMap<String, VerifyCacheEntry> {
    fs::read_to_string(cache_path(state_dir)).ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_cache(state_dir: &Path, entries: &HashMap<String, VerifyCacheEntry>) -> Result<(), String> {
    let path = cache_path(state_dir);
    let tmp = state_dir.join(format!("verify-cache.json.tmp.{}", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(entries).map_err(|e| format!("serialize verify cache: {}", e))?)
        .map_err(|e| format!("write verify cache: {}", e))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename verify cache: {}", e))
}

fn now_ts() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn git_output(dir: &str, args: &[&str]) -> Option<String> {
    Command::new("git").args(args).current_dir(dir).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn git_info(path: &str) -> (String, bool) {
    let head = git_output(path, &["rev-parse", "HEAD"]).unwrap_or_default();
    let clean = git_output(path, &["status", "--porcelain"]).is_some_and(|s| s.is_empty());
    (head, clean)
}

fn output_tail(output: String) -> String {
    let chars: Vec<char> = output.chars().collect();
    if chars.len() <= OUTPUT_LIMIT {
        return output;
    }
    let tail: String = chars[chars.len() - OUTPUT_LIMIT..].iter().collect();
    format!("... [truncated] ...\n{}", tail)
}

fn run_acceptance(cmd: &str, cwd: &str, timeout_s: u64) -> (Option<i32>, String, bool) {
    let mut command = Command::new("bash");
    command.arg("-lc").arg(cmd).current_dir(cwd)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return (None, format!("error: {}", e), false),
    };
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx_o, rx_o) = mpsc::channel();
    let (tx_e, rx_e) = mpsc::channel();
    thread::spawn(move || { let mut b = Vec::new(); let _ = stdout.read_to_end(&mut b); let _ = tx_o.send(b); });
    thread::spawn(move || { let mut b = Vec::new(); let _ = stderr.read_to_end(&mut b); let _ = tx_e.send(b); });
    let deadline = Instant::now() + Duration::from_secs(timeout_s.max(1));
    let mut timed_out = false;
    let status = loop {
        if let Some(st) = child.try_wait().unwrap_or(None) {
            break Some(st);
        }
        if Instant::now() >= deadline {
            timed_out = true;
            terminate_child(&mut child);
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let out = String::from_utf8_lossy(&rx_o.recv().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&rx_e.recv().unwrap_or_default()).into_owned();
    let mut combined = out;
    if !combined.is_empty() && !err.is_empty() {
        combined.push('\n');
    }
    combined.push_str(&err);
    let tail = if timed_out {
        format!("timed out after {}s\n{}", timeout_s, output_tail(combined))
    } else {
        output_tail(combined)
    };
    (status.and_then(|s| s.code()), tail, timed_out)
}

impl Engine {
    fn notice(&self, workspace_id: &str, text: String) {
        let agent_id = self.rt.state.lock().unwrap().agents.iter()
            .find(|a| a.workspace == workspace_id).map(|a| a.id.clone()).unwrap_or_default();
        let _ = self.tx.send((agent_id, EngineEvent::Notice(text)));
    }

    fn set_workspace_result(&self, workspace_id: &str, result: &VerifyResult) {
        let mut state = self.rt.state.lock().unwrap();
        if let Some(ws) = state.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.verify = Some(result.clone());
        }
        let _ = crate::save_state(&self.rt.state_dir, &state);
    }

    pub fn set_acceptance_cmd(&self, workspace_id: &str, cmd: &str) -> Result<(), String> {
        let value = cmd.trim();
        let mut state = self.rt.state.lock().unwrap();
        let ws = state.workspaces.iter_mut().find(|w| w.id == workspace_id)
            .ok_or_else(|| format!("unknown workspace {}", workspace_id))?;
        ws.acceptance_cmd = if value.is_empty() { None } else { Some(value.to_string()) };
        let mut cache = load_cache(&self.rt.state_dir);
        cache.remove(workspace_id);
        save_cache(&self.rt.state_dir, &cache)?;
        crate::save_state(&self.rt.state_dir, &state)
    }

    pub fn verify_workspace(&self, workspace_id: &str, force: bool) -> Result<VerifyResult, String> {
        let ws: Workspace = self.rt.state.lock().unwrap().workspaces.iter()
            .find(|w| w.id == workspace_id).cloned()
            .ok_or_else(|| format!("unknown workspace {}", workspace_id))?;
        let cmd = ws.acceptance_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty())
            .ok_or_else(|| "no acceptance command set".to_string())?;
        let cmd = cmd.to_string();
        let (head, clean) = git_info(&ws.path);
        let mut cache = load_cache(&self.rt.state_dir);
        if !force && clean && !head.is_empty() {
            if let Some(entry) = cache.get(workspace_id) {
                if entry.path == ws.path && entry.head == head && entry.cmd == cmd && entry.passed {
                    let result = VerifyResult {
                        cmd, exit: Some(0), status: "passed".into(), head, ts: now_ts(),
                        output_tail: String::new(), cached: true,
                    };
                    self.set_workspace_result(workspace_id, &result);
                    self.notice(workspace_id, format!("verify passed (cached) for {}", ws.name));
                    return Ok(result);
                }
            }
        }
        let running = VerifyResult {
            cmd: cmd.clone(), exit: None, status: "running".into(), head: head.clone(),
            ts: now_ts(), output_tail: String::new(), cached: false,
        };
        self.set_workspace_result(workspace_id, &running);
        let timeout_s = self.rt.config.acceptance_timeout_s;
        let (exit, output_tail, timed_out) = run_acceptance(&cmd, &ws.path, timeout_s);
        let passed = !timed_out && exit == Some(0);
        let result = VerifyResult {
            cmd: cmd.clone(), exit, status: if passed { "passed" } else { "failed" }.into(),
            head, ts: now_ts(), output_tail, cached: false,
        };
        self.set_workspace_result(workspace_id, &result);
        if passed && clean && !result.head.is_empty() {
            cache.insert(workspace_id.to_string(), VerifyCacheEntry {
                path: ws.path.clone(), head: result.head.clone(), cmd, passed: true,
            });
        } else {
            cache.remove(workspace_id);
        }
        save_cache(&self.rt.state_dir, &cache)?;
        let notice = if passed {
            format!("verify passed for {}", ws.name)
        } else {
            format!("verify failed for {} (exit {:?}): {}", ws.name, exit,
                crate::gui::model::shorten(&result.output_tail.replace(['\r', '\n'], " "), 200))
        };
        self.notice(workspace_id, notice);
        Ok(result)
    }

    pub fn land_workspace(&self, workspace_id: &str, message: &str) -> Result<String, String> {
        let ws: Workspace = self.rt.state.lock().unwrap().workspaces.iter()
            .find(|w| w.id == workspace_id).cloned()
            .ok_or_else(|| format!("unknown workspace {}", workspace_id))?;
        let result = self.verify_workspace(workspace_id, true)?;
        let fail = |engine: &Engine, text: String| -> Result<String, String> {
            engine.notice(workspace_id, format!("land failed for {}: {}", ws.name, text));
            Err(text)
        };
        if result.status != "passed" {
            return fail(self, format!("acceptance failed (exit {:?})", result.exit));
        }
        if git_output(&ws.path, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
            return fail(self, format!("not a git repository: {}", ws.path));
        }
        let add = Command::new("git").args(["add", "-A"]).current_dir(&ws.path).output()
            .map_err(|e| format!("cannot run git add: {}", e))?;
        if !add.status.success() {
            return fail(self, format!("git add failed: {}", String::from_utf8_lossy(&add.stderr).trim()));
        }
        let commit = Command::new("git").args(["commit", "-m", message]).current_dir(&ws.path).output()
            .map_err(|e| format!("cannot run git commit: {}", e))?;
        if !commit.status.success() {
            let err = String::from_utf8_lossy(&commit.stderr);
            let err = if err.trim().is_empty() { String::from_utf8_lossy(&commit.stdout) } else { err };
            let err = err.trim();
            let text = if err.contains("nothing to commit") {
                "nothing to commit".to_string()
            } else {
                format!("git commit failed: {}", err)
            };
            return fail(self, text);
        }
        let head = git_output(&ws.path, &["rev-parse", "HEAD"]).unwrap_or_default();
        let short: String = head.chars().take(7).collect();
        let summary = format!("landed {} in {}", short, ws.name);
        self.notice(workspace_id, summary.clone());
        Ok(summary)
    }
}
