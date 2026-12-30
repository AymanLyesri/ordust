use super::metrics::{self, Agg, SessionMetrics};
use serde::Serialize;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const POLL_S: f64 = 3.0;

#[derive(Clone, Debug, Serialize)]
pub struct ArmPlan {
    pub cwd: String,
    pub session_dir: Option<String>,
    pub state_dir: Option<String>,
    pub log: String,
    pub argv: Vec<String>,
    pub stdin_prompt: Option<String>,
    pub objective_cmd: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ArmOutcome {
    pub status: String,
    pub stop_reason: String,
    pub objective_pass: bool,
    pub timed_out: bool,
    pub elapsed_s: f64,
    pub objective_tail: Vec<String>,
    pub sessions: Vec<SessionMetrics>,
    pub aggregate: Agg,
}

pub fn run_objective(cmd: &str, cwd: &str, timeout_s: u64) -> (Option<i32>, String, bool) {
    let mut command = Command::new("bash");
    command.arg("-lc").arg(cmd).current_dir(cwd)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child: Child = match command.spawn() {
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
        if let Some(st) = child.try_wait().unwrap_or(None) { break Some(st); }
        if Instant::now() >= deadline {
            timed_out = true;
            crate::tools::terminate_child(&mut child);
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let out = String::from_utf8_lossy(&rx_o.recv().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&rx_e.recv().unwrap_or_default()).into_owned();
    let mut combined = out;
    if !combined.is_empty() && !err.is_empty() { combined.push('\n'); }
    combined.push_str(&err);
    let text: String = combined.chars().rev().take(4096).collect::<Vec<_>>().into_iter().rev().collect();
    let text = if timed_out { format!("timed out after {}s\n{}", timeout_s, text) } else { text };
    (status.and_then(|s| s.code()), text, timed_out)
}

pub fn run_arm(plan: &ArmPlan, timeout_s: u64, price_dir: Option<&Path>, is_ordust: bool, model_hint: Option<&str>) -> Result<ArmOutcome, String> {
    let cwd = PathBuf::from(&plan.cwd);
    fs::create_dir_all(&cwd).map_err(|e| format!("create {}: {}", cwd.display(), e))?;
    if let Some(dir) = &plan.session_dir {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {}", dir, e))?;
    }
    if let Some(dir) = &plan.state_dir {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {}", dir, e))?;
    }
    if let Some(parent) = Path::new(&plan.log).parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {}", parent.display(), e))?;
    }
    let log = File::create(&plan.log).map_err(|e| format!("create log {}: {}", plan.log, e))?;
    let err_log = log.try_clone().map_err(|e| format!("clone log: {}", e))?;
    let mut command = Command::new(&plan.argv[0]);
    command.args(&plan.argv[1..]).current_dir(&cwd)
        .stdin(if plan.stdin_prompt.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::from(log)).stderr(Stdio::from(err_log));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|e| format!("spawn {}: {}", plan.argv[0], e))?;
    if let Some(prompt) = &plan.stdin_prompt {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
    }
    let start = Instant::now();
    let mut timed_out = false;
    let mut reason = "exited";
    let mut objective: Option<(Option<i32>, String, bool)> = None;
    let loop_result: Result<(), String> = (|| {
        'poll: loop {
            let elapsed = start.elapsed().as_secs_f64();
            let remaining = (timeout_s as f64 - elapsed).max(1.0).min(60.0) as u64;
            objective = Some(run_objective(&plan.objective_cmd, &plan.cwd, remaining));
            if objective.as_ref().and_then(|o| o.0) == Some(0) {
                reason = "objective";
                break 'poll;
            }
            if child.try_wait().map_err(|e| format!("wait for {}: {}", plan.argv[0], e))?.is_some() {
                let state_dir = if is_ordust { plan.state_dir.as_deref() } else { None };
                let children_alive = state_dir
                    .map(|dir| !ordust_child_pids(Path::new(dir)).is_empty()).unwrap_or(false);
                if !children_alive {
                    let mut exited = true;
                    if let Some(dir) = state_dir {
                        let grace = Instant::now() + Duration::from_millis(1000);
                        while Instant::now() < grace {
                            if start.elapsed().as_secs_f64() >= timeout_s as f64 {
                                timed_out = true;
                                reason = "timeout";
                                break 'poll;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                            let remaining = (timeout_s as f64 - start.elapsed().as_secs_f64()).max(1.0).min(60.0) as u64;
                            objective = Some(run_objective(&plan.objective_cmd, &plan.cwd, remaining));
                            if objective.as_ref().and_then(|o| o.0) == Some(0) {
                                reason = "objective";
                                break 'poll;
                            }
                            if !ordust_child_pids(Path::new(dir)).is_empty() {
                                exited = false;
                                break;
                            }
                        }
                    }
                    if exited {
                        reason = "exited";
                        break 'poll;
                    }
                }
            }
            if start.elapsed().as_secs_f64() >= timeout_s as f64 {
                timed_out = true;
                reason = "timeout";
                break 'poll;
            }
            let sleep = POLL_S.min((timeout_s as f64 - start.elapsed().as_secs_f64()).max(0.0));
            std::thread::sleep(Duration::from_secs_f64(sleep));
        }
        Ok(())
    })();
    crate::tools::terminate_child(&mut child);
    if is_ordust {
        if let Some(dir) = &plan.state_dir {
            cleanup_ordust_children(Path::new(dir));
        }
    }
    loop_result?;
    if reason != "objective" {
        objective = Some(run_objective(&plan.objective_cmd, &plan.cwd, 60));
    }
    let (exit, output, obj_timed_out) = objective.unwrap_or((None, String::new(), false));
    let objective_pass = exit == Some(0) && !obj_timed_out;
    let tail: Vec<String> = output.lines().map(str::to_string).rev().take(5).collect::<Vec<_>>()
        .into_iter().rev().collect();
    let sessions = if is_ordust {
        metrics::collect_ordust_sessions(Path::new(plan.state_dir.as_deref().unwrap_or("")), price_dir, model_hint)
    } else {
        metrics::collect_plain_sessions(
            Path::new(plan.session_dir.as_deref().unwrap_or("")), price_dir)
    };
    let aggregate = metrics::aggregate(&sessions);
    let status = if timed_out { "timed_out" } else if objective_pass { "pass" } else { "fail" };
    Ok(ArmOutcome {
        status: status.into(), stop_reason: reason.into(), objective_pass, timed_out,
        elapsed_s: start.elapsed().as_secs_f64(), objective_tail: tail, sessions, aggregate,
    })
}

fn proc_cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    let args: Vec<String> = raw.split(|b| *b == 0)
        .filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    if args.is_empty() { None } else { Some(args) }
}

fn proc_ppid(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

fn ancestors() -> Vec<u32> {
    let mut out = vec![std::process::id()];
    let mut cur = std::process::id();
    while let Some(parent) = proc_ppid(cur) {
        if parent == cur || parent <= 1 || out.contains(&parent) { break; }
        out.push(parent);
        cur = parent;
    }
    out
}

fn signal(pid: u32, sig: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid as i32, sig); }
}

fn ordust_child_pids(state_dir: &Path) -> Vec<u32> {
    let target = fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
    let target_s = target.to_string_lossy().into_owned();
    let env_token = format!("ORDUST_STATE_DIR={}", target_s);
    let skip = ancestors();
    let mut matched = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else { return matched; };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.chars().all(|c| c.is_ascii_digit()) { continue; }
        let Ok(pid) = name.parse::<u32>() else { continue; };
        if skip.contains(&pid) { continue; }
        let cmdline = match proc_cmdline(pid) { Some(args) => args, None => continue };
        let flag_match = cmdline.windows(2).any(|w| w[0] == "--state-dir" && w[1] == target_s)
            || cmdline.iter().any(|a| a == &format!("--state-dir={}", target_s));
        let env_match = !flag_match && fs::read(format!("/proc/{}/environ", pid)).ok()
            .map(|raw| String::from_utf8_lossy(&raw).contains(&env_token)).unwrap_or(false);
        if flag_match || env_match { matched.push(pid); }
    }
    matched
}

pub fn cleanup_ordust_children(state_dir: &Path) -> usize {
    let matched = ordust_child_pids(state_dir);
    for pid in &matched { signal(*pid, 15); }
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        if matched.iter().all(|pid| proc_cmdline(*pid).is_none()) || Instant::now() >= deadline { break; }
        std::thread::sleep(Duration::from_millis(20));
    }
    for pid in &matched {
        if proc_cmdline(*pid).is_some() { signal(*pid, 9); }
    }
    matched.len()
}
