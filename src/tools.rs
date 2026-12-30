mod policy;
mod search;

pub use policy::bash_policy_violation;

use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use crate::path::absolute;
use crate::state::{new_agent, set_blocked};
use crate::types::{AgentCtx, ChannelEventSink, EngineEvent, EventSink, IoEventSink, PermissionMode, Runtime, StderrWriter, Wait, WaitReply};
use crate::{HARD_MAX_TOOL_OUTPUT_BYTES, MAX_CHILDREN, MAX_DEPTH, MAX_OUTPUT_LINES};
use crate::engine::run_agent;

fn resolve_path(path: &str, cwd: &Path) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
}

fn canonical_or_normalized(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    if let Some(parent) = path.parent() {
        if let Ok(c) = fs::canonicalize(parent) {
            if let Some(name) = path.file_name() {
                return c.join(name);
            }
            return c;
        }
    }
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => { out.pop(); }
            Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn inside_cwd(path: &Path, cwd: &Path) -> bool {
    canonical_or_normalized(path).starts_with(canonical_or_normalized(cwd))
}

pub(crate) fn needs_approval(name: &str, args: &Value, cwd: &Path, mode: PermissionMode) -> bool {
    match mode {
        PermissionMode::Yolo => false,
        PermissionMode::Strict => !matches!(name, "read" | "grep" | "glob"),
        PermissionMode::Auto => match name {
            "read" | "grep" | "glob" | "write" | "edit" => match args["path"].as_str() {
                Some(raw) if !raw.trim().is_empty() => !inside_cwd(&resolve_path(raw, cwd), cwd),
                _ => false,
            },
            _ => true,
        },
    }
}

pub(crate) fn execute_tool(name: &str, arguments: &str, rt: &Arc<Runtime>, ctx: &AgentCtx, cancel: &AtomicBool, sink: &mut dyn EventSink) -> String {
    let cap = rt.config.tool_output_cap.min(HARD_MAX_TOOL_OUTPUT_BYTES);
    let result = execute_tool_inner(name, arguments, rt, ctx, cancel, cap, sink);
    truncate(&result, cap)
}

fn execute_tool_inner(name: &str, arguments: &str, rt: &Arc<Runtime>, ctx: &AgentCtx, cancel: &AtomicBool, cap: usize, sink: &mut dyn EventSink) -> String {
    if cancel.load(Ordering::SeqCst) {
        return crate::CANCELLED.into();
    }
    let args: Value = match serde_json::from_str(arguments) {
        Ok(v) => v,
        Err(e) => return format!("error: invalid tool arguments: {}", e),
    };
    if !args.is_object() {
        return "error: tool arguments must be a JSON object".into();
    }
    let field = |k: &str| args[k].as_str();
    let path_of = |k: &str| field(k).map(|p| resolve_path(p, &ctx.cwd));
    match name {
        "bash" => tool_bash(&args, &ctx.cwd, cancel, cap, &ctx.id, &rt.state_dir, sink),
        "read" => {
            let Some(path) = path_of("path") else { return "error: missing path".into() };
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(e) => return format!("error: {}", e),
            };
            if crate::image::detect(&bytes).is_some() {
                if bytes.len() > crate::image::MAX_IMAGE_BYTES {
                    return format!("error: image {} is {} bytes, over the {} byte cap",
                        path.display(), bytes.len(), crate::image::MAX_IMAGE_BYTES);
                }
                let mut text = crate::image::describe(&bytes, &path);
                if !text.starts_with("error:") {
                    text.push_str(&format!(" | image-path: {}", absolute(&args["path"].as_str().unwrap())));
                }
                return text;
            }
            let content = match String::from_utf8(bytes) {
                Ok(c) => c,
                Err(e) => return format!("error: {}", e),
            };
            let offset = args["offset"].as_u64().unwrap_or(1) as usize;
            if offset == 0 {
                return "error: offset must be >= 1".into();
            }
            let limit = args["limit"].as_u64().map(|n| n as usize).unwrap_or(usize::MAX);
            let selected: String = content.lines().skip(offset - 1).take(limit).collect::<Vec<_>>().join("\n");
            truncate_head(&selected, cap)
        }
        "write" => {
            let (Some(path), Some(content)) = (path_of("path"), field("content")) else {
                return "error: write requires path and content".into()
            };
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        return format!("error: {}", e);
                    }
                }
            }
            let before = fs::read_to_string(&path).unwrap_or_default();
            match fs::write(&path, content) {
                Ok(()) => {
                    let mut out = format!("wrote {} bytes to {}", content.len(), path.display());
                    let label = path.strip_prefix(&ctx.cwd).unwrap_or(&path).display().to_string();
                    let diff = crate::diff::unified_diff(&label, &before, content);
                    if !diff.is_empty() {
                        out.push('\n');
                        out.push_str(&diff);
                    }
                    out
                }
                Err(e) => format!("error: {}", e),
            }
        }
        "edit" => {
            let (Some(path), Some(old), Some(new)) = (path_of("path"), field("old"), field("new")) else {
                return "error: edit requires path, old and new".into()
            };
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => return format!("error: {}", e),
            };
            let count = content.matches(old).count();
            if count != 1 {
                return format!("error: expected exactly 1 match for old text, found {}", count);
            }
            let updated = content.replacen(old, new, 1);
            match fs::write(&path, &updated) {
                Ok(()) => {
                    let mut out = format!("edited {}", path.display());
                    let label = path.strip_prefix(&ctx.cwd).unwrap_or(&path).display().to_string();
                    let diff = crate::diff::unified_diff(&label, &content, &updated);
                    if !diff.is_empty() {
                        out.push('\n');
                        out.push_str(&diff);
                    }
                    out
                }
                Err(e) => format!("error: {}", e),
            }
        }
        "grep" => search::tool_grep(&args, &ctx.cwd, cap),
        "glob" => search::tool_glob(&args, &ctx.cwd, cap),
        "spawn_agent" => tool_spawn_agent(&args, rt, ctx),
        "ask_user" => tool_ask_user(&args, rt, ctx, cancel),
        _ => format!("error: unknown tool {}", name),
    }
}

fn tool_ask_user(args: &Value, rt: &Arc<Runtime>, ctx: &AgentCtx, cancel: &AtomicBool) -> String {
    let Some(question) = args["question"].as_str().map(str::trim).filter(|q| !q.is_empty()) else {
        return "error: ask_user requires a non-empty question".into();
    };
    let question = question.to_string();
    let options: Vec<String> = args["options"].as_array()
        .map(|items| items.iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)).collect())
        .unwrap_or_default();
    if rt.events.is_none() {
        let mut err = StderrWriter;
        let _ = writeln!(err, "{}", question);
        return "error: no interactive user (headless)".into();
    }
    let mut asks = rt.asks.lock().unwrap();
    asks.insert(ctx.id.clone(), (Wait::Question, None));
    set_blocked(rt, &ctx.id, &question, options);
    if let Some(tx) = &rt.events {
        let _ = tx.send((ctx.id.clone(), EngineEvent::Status("blocked".into())));
    }
    loop {
        if cancel.load(Ordering::SeqCst)
            || crate::orchestration::runtime::is_paused(&rt.state_dir, &ctx.id) {
            asks.remove(&ctx.id);
            cancel.store(true, Ordering::SeqCst);
            return crate::CANCELLED.into();
        }
        if let Some(WaitReply::Question(reply)) = asks.get(&ctx.id).and_then(|(_, d)| d.clone()) {
            asks.remove(&ctx.id);
            return reply;
        }
        asks = rt.ask_condvar.wait_timeout(asks, Duration::from_millis(200)).unwrap().0;
    }
}

fn tool_spawn_agent(args: &Value, rt: &Arc<Runtime>, ctx: &AgentCtx) -> String {
    let Some(prompt) = args["prompt"].as_str() else { return "error: spawn_agent requires prompt".into() };
    if prompt.trim().is_empty() {
        return "error: prompt must not be empty".into();
    }
    let name = args["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("child").to_string();
    let explicit_role = args["role"].as_str().or_else(|| args["profile"].as_str());
    let profile = match crate::profiles::resolve_child_profile(&ctx.profile, &ctx.cwd, explicit_role, &name) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let child_cwd = match args["dir"].as_str() {
        Some(d) if !d.trim().is_empty() => resolve_path(d, &ctx.cwd),
        _ => ctx.cwd.clone(),
    };
    let child = {
        let mut state = rt.state.lock().unwrap();
        let children = state.agents.iter().filter(|a| a.parent_id.as_deref() == Some(&ctx.id)).count();
        if children >= MAX_CHILDREN {
            return format!("error: max children ({}) exceeded for agent {}", MAX_CHILDREN, ctx.name);
        }
        if ctx.depth >= MAX_DEPTH {
            return format!("error: max depth ({}) exceeded", MAX_DEPTH);
        }
        if let Err(e) = fs::create_dir_all(&child_cwd) {
            return format!("error: {}", e);
        }
        let mut child = new_agent(&mut state, Some(ctx.id.clone()), &name, &ctx.workspace, &child_cwd, &rt.state_dir);
        child.profile = profile.clone();
        child.parent_notified = true;
        state.agents.push(child.clone());
        drop(state);
        child
    };
    rt.own_agent(&child.id);
    if let Err(e) = rt.save_state() {
        return format!("error: saving state: {}", e);
    }
    let child_ctx = AgentCtx {
        id: child.id, name: child.name, profile, workspace: child.workspace, cwd: child_cwd, depth: ctx.depth + 1,
    };
    let child_name = child_ctx.name.clone();
    let rt2 = Arc::clone(rt);
    let prompt = prompt.to_string();
    let result = thread::spawn(move || {
        let mut captured = Vec::new();
        let mut err = StderrWriter;
        match rt2.events.clone() {
            Some(tx) => {
                let mut sink = ChannelEventSink { agent_id: child_ctx.id.clone(), tx };
                run_agent(&rt2, &child_ctx, &prompt, &mut sink)
            }
            None => {
                let mut sink = IoEventSink { out: &mut captured, err: &mut err };
                run_agent(&rt2, &child_ctx, &prompt, &mut sink)
            }
        }
    }).join();
    match result {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => format!("error: child agent {} failed: {}", child_name, e),
        Err(_) => format!("error: child agent {} panicked", child_name),
    }
}

pub(crate) fn terminate_child(child: &mut Child) {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn killpg(pgrp: i32, sig: i32) -> i32;
        }
        let pgid = child.id() as i32;
        unsafe { killpg(pgid, 15); }
        thread::sleep(Duration::from_millis(30));
        unsafe { killpg(pgid, 9); }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn tool_bash(args: &Value, cwd: &Path, cancel: &AtomicBool, cap: usize, agent_id: &str, state_dir: &Path, sink: &mut dyn EventSink) -> String {
    let Some(command) = args["command"].as_str() else { return "error: missing command".into() };
    if let Some(reason) = bash_policy_violation(command) {
        return format!("error: bash file edits are blocked by tool policy ({}); use the edit or write tool for file changes (bash is for builds, tests, git and system commands).", reason);
    }
    let timeout_s = args["timeout_s"].as_f64().unwrap_or(60.0).clamp(0.1, 600.0);
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command).current_dir(cwd)
        .env("ORDUST_AGENT_ID", agent_id)
        .env("ORDUST_STATE_DIR", state_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return format!("error: {}", e),
    };
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel::<(usize, Vec<u8>)>();
    let out_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let err_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    fn spawn_reader<R: Read + Send + 'static>(mut stream: R, id: usize, buf: Arc<Mutex<Vec<u8>>>, tx: mpsc::Sender<(usize, Vec<u8>)>) {
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.lock().unwrap().extend_from_slice(&chunk[..n]);
                        if tx.send((id, chunk[..n].to_vec())).is_err() { break; }
                    }
                }
            }
        });
    }
    spawn_reader(stdout, 0, out_buf.clone(), tx.clone());
    spawn_reader(stderr, 1, err_buf.clone(), tx);
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_s);
    let mut pending = String::new();
    let mut since: Option<Instant> = None;
    let flush = |pending: &mut String, since: &mut Option<Instant>, sink: &mut dyn EventSink| {
        if !pending.is_empty() {
            sink.emit(EngineEvent::ToolOutput { name: "bash".into(), chunk: std::mem::take(pending) });
        }
        since.take();
    };
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            terminate_child(&mut child);
            break None;
        }
        let mut flushed = false;
        while !flushed {
            let wait = since.map(|t| Duration::from_millis(50).saturating_sub(t.elapsed()))
                .unwrap_or(Duration::from_millis(20))
                .min(Duration::from_millis(20));
            match rx.recv_timeout(wait) {
                Ok((_, bytes)) => {
                    pending.push_str(&String::from_utf8_lossy(&bytes));
                    if since.is_none() { since = Some(Instant::now()); }
                    if pending.len() >= 4096 || since.is_some_and(|t| t.elapsed() >= Duration::from_millis(50)) {
                        flush(&mut pending, &mut since, sink);
                        flushed = true;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if since.is_some_and(|t| t.elapsed() >= Duration::from_millis(50)) {
                        flush(&mut pending, &mut since, sink);
                    }
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    flush(&mut pending, &mut since, sink);
                    break;
                }
            }
        }
        if let Some(st) = child.try_wait().unwrap_or(None) {
            break Some(st);
        }
        if Instant::now() >= deadline {
            terminate_child(&mut child);
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let drain_deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < drain_deadline {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok((_, bytes)) => {
                pending.push_str(&String::from_utf8_lossy(&bytes));
                if pending.len() >= 4096 {
                    flush(&mut pending, &mut since, sink);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => if Instant::now() >= drain_deadline { break; },
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    flush(&mut pending, &mut since, sink);
    let mut output = String::from_utf8_lossy(&out_buf.lock().unwrap()).into_owned();
    output.push_str(&String::from_utf8_lossy(&err_buf.lock().unwrap()));
    let header = match status {
        Some(st) => format!("exit code: {}", st.code().unwrap_or(-1)),
        None if cancel.load(Ordering::SeqCst) => "cancelled".into(),
        None => format!("timed out after {}s", timeout_s),
    };
    format!("{}\n{}", header, truncate_tail(&output, cap.saturating_sub(header.len() + 1)))
}

fn byte_prefix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn byte_suffix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn bounded_prefix(s: &str, max_bytes: usize, max_lines: usize) -> String {
    let limited = if s.lines().count() > max_lines {
        s.lines().take(max_lines).collect::<Vec<_>>().join("\n")
    } else {
        s.to_string()
    };
    byte_prefix(&limited, max_bytes).to_string()
}

fn bounded_suffix(s: &str, max_bytes: usize, max_lines: usize) -> String {
    let limited = if s.lines().count() > max_lines {
        let lines: Vec<&str> = s.lines().collect();
        let start = lines.len().saturating_sub(max_lines);
        lines[start..].join("\n")
    } else {
        s.to_string()
    };
    byte_suffix(&limited, max_bytes).to_string()
}

fn truncate_preview(s: &str, max: usize, head_share: usize) -> String {
    let cap = max.min(HARD_MAX_TOOL_OUTPUT_BYTES);
    let omit_bytes = s.len().saturating_sub(cap);
    let omit_lines = s.lines().count().saturating_sub(MAX_OUTPUT_LINES);
    if omit_bytes == 0 && omit_lines == 0 {
        return s.to_string();
    }
    let marker = match (omit_bytes, omit_lines) {
        (0, lines) => format!("... [truncated {} lines] ...", lines),
        (bytes, 0) => format!("... [truncated {} bytes] ...", bytes),
        (bytes, lines) => format!("... [truncated {} bytes, {} lines] ...", bytes, lines),
    };
    let sep = if head_share < 4 { 2 } else { 1 };
    if marker.len() + sep > cap {
        return bounded_prefix(s, cap, MAX_OUTPUT_LINES);
    }
    let budget = cap - marker.len() - sep;
    let head_bytes = budget * head_share / 4;
    let tail_bytes = budget - head_bytes;
    let line_budget = MAX_OUTPUT_LINES.saturating_sub(sep);
    let head_lines = line_budget * head_share / 4;
    let tail_lines = line_budget - head_lines;
    let head = bounded_prefix(s, head_bytes, head_lines);
    let tail = bounded_suffix(s, tail_bytes, tail_lines);
    if tail.is_empty() {
        format!("{}\n{}", head, marker)
    } else {
        format!("{}\n{}\n{}", head, marker, tail)
    }
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    truncate_preview(s, max, 3)
}

fn truncate_head(s: &str, max: usize) -> String {
    truncate_preview(s, max, 4)
}

fn truncate_tail(s: &str, max: usize) -> String {
    truncate_preview(s, max, 1)
}
