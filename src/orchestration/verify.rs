use super::paths::{atomic_write, iso, OrdoError, OrdoPaths};
use super::registry::{self, Record};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: usize = 4096;

#[derive(Clone, Debug)]
pub struct VerifyOutcome {
    pub exit: Option<i32>,
    pub output: String,
    pub timed_out: bool,
    pub cached: bool,
    pub head: String,
    pub tree: String,
    pub cmd: String,
    pub worktree: String,
}

fn load_cache(paths: &OrdoPaths) -> BTreeMap<String, serde_json::Value> {
    fs::read_to_string(paths.cache()).ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_cache(paths: &OrdoPaths, cache: &BTreeMap<String, serde_json::Value>) -> Result<(), OrdoError> {
    let data = serde_json::to_string_pretty(cache)
        .map_err(|e| OrdoError::new(1, format!("serialize verify cache: {}", e)))?;
    atomic_write(&paths.cache(), format!("{}\n", data).as_bytes())
}

fn cache_key(worktree: &str, head: &str, tree: &str, cmd: &str) -> String {
    serde_json::json!({"worktree": worktree, "head": head, "tree": tree, "cmd": cmd}).to_string()
}

fn tail(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= OUTPUT_LIMIT {
        return text.to_string();
    }
    let start = chars.len() - OUTPUT_LIMIT;
    format!("... [truncated] ...\n{}", chars[start..].iter().collect::<String>())
}

pub fn run_acceptance(cmd: &str, cwd: &str, timeout_s: u64) -> (Option<i32>, String, bool) {
    let mut command = Command::new("bash");
    command.arg("-lc").arg(cmd).current_dir(cwd)
        .stdout(Stdio::piped()).stderr(Stdio::piped());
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
        if let Some(st) = child.try_wait().unwrap_or(None) {
            break Some(st);
        }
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
    if !combined.is_empty() && !err.is_empty() {
        combined.push('\n');
    }
    combined.push_str(&err);
    let text = if timed_out {
        format!("timed out after {}s\n{}", timeout_s, tail(&combined))
    } else {
        tail(&combined)
    };
    (status.and_then(|s| s.code()), text, timed_out)
}

pub fn timeout_for(rec: &Record, cli_timeout: Option<u64>) -> Result<u64, OrdoError> {
    if let Some(t) = cli_timeout {
        if t == 0 || t > registry::MAX_TIMEOUT_S {
            return Err(OrdoError::new(2, format!(
                "refusing: --timeout must be an integer in 1..{}", registry::MAX_TIMEOUT_S)));
        }
        return Ok(t);
    }
    if let Some(t) = rec.acceptance_timeout {
        if t == 0 || t > registry::MAX_TIMEOUT_S {
            return Err(OrdoError::new(2, format!(
                "refusing: acceptance_timeout must be an integer in 1..{}", registry::MAX_TIMEOUT_S)));
        }
        return Ok(t);
    }
    Ok(600)
}

pub fn acceptance_cmd(rec: &Record, slug: &str) -> Result<String, OrdoError> {
    rec.acceptance_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| OrdoError::new(1, format!(
            "refusing: {} has no acceptance_cmd; pass --acceptance-cmd on ordust ordo start", slug)))
}

pub fn verify_record(paths: &OrdoPaths, slug: &str, cli_timeout: Option<u64>, fresh: bool) -> Result<VerifyOutcome, OrdoError> {
    let (_key, rec) = registry::get_record(paths, slug)?;
    let cmd = acceptance_cmd(&rec, slug)?;
    let timeout_s = timeout_for(&rec, cli_timeout)?;
    let worktree = if rec.worktree.is_empty() {
        std::env::current_dir().map_err(|e| OrdoError::new(1, e.to_string()))?.to_string_lossy().into_owned()
    } else {
        rec.worktree.clone()
    };
    let head = registry::git_head(&worktree).unwrap_or_default();
    let tree = registry::git_tree(&worktree).unwrap_or_default();
    let clean = !head.is_empty() && !tree.is_empty() && !registry::git_dirty(&worktree);
    let key = cache_key(&worktree, &head, &tree, &cmd);
    let log_path = paths.logs().join(format!("verify-{}.log", slug));
    if !fresh && clean {
        let cache = load_cache(paths);
        if cache.get(&key).and_then(|v| v.get("exit")).and_then(|v| v.as_i64()) == Some(0) {
            println!("verify: cached pass for {} (exit 0)", slug);
            println!("head: {}", head);
            println!("tree: {}", tree);
            println!("worktree: {}", worktree);
            return Ok(VerifyOutcome {
                exit: Some(0), output: String::new(), timed_out: false,
                cached: true, head, tree, cmd, worktree,
            });
        }
    }
    let (exit, output, timed_out) = run_acceptance(&cmd, &worktree, timeout_s);
    let _ = atomic_write(&log_path, format!("$ {}\n{}\n", cmd, output).as_bytes());
    if exit == Some(0) && !timed_out && clean {
        let mut cache = load_cache(paths);
        cache.insert(key, serde_json::json!({"exit": 0, "ts": iso()}));
        save_cache(paths, &cache)?;
    }
    println!("verify: {} (exit {:?})", if exit == Some(0) && !timed_out { "passed" } else { "failed" }, exit);
    println!("head: {}", head);
    println!("tree: {}", tree);
    println!("worktree: {}", worktree);
    if !output.trim().is_empty() {
        println!("{}", output.trim_end());
    }
    Ok(VerifyOutcome {
        exit, output, timed_out, cached: false, head, tree, cmd, worktree,
    })
}

pub fn cmd_verify(paths: &OrdoPaths, slug: &str, cli_timeout: Option<u64>) -> Result<(), OrdoError> {
    let outcome = verify_record(paths, slug, cli_timeout, false)?;
    if outcome.timed_out || outcome.exit != Some(0) {
        return Err(OrdoError::new(1, format!("verify failed for {} (exit {:?})", slug, outcome.exit)));
    }
    Ok(())
}
