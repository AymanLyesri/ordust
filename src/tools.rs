mod search;

use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};
use crate::state::{new_agent, save_state, set_blocked};
use crate::types::{AgentCtx, ChannelEventSink, EngineEvent, IoEventSink, PermissionMode, Runtime, StderrWriter, Wait, WaitReply};
use crate::{MAX_CHILDREN, MAX_DEPTH};

const MAX_OUTPUT_LINES: usize = 200;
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

pub(crate) fn execute_tool(name: &str, arguments: &str, rt: &Arc<Runtime>, ctx: &AgentCtx, cancel: &AtomicBool) -> String {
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
    let cap = rt.config.tool_output_cap;
    let field = |k: &str| args[k].as_str();
    let path_of = |k: &str| field(k).map(|p| resolve_path(p, &ctx.cwd));
    match name {
        "bash" => tool_bash(&args, &ctx.cwd, cancel, cap),
        "read" => {
            let Some(path) = path_of("path") else { return "error: missing path".into() };
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => return format!("error: {}", e),
            };
            let offset = args["offset"].as_u64().unwrap_or(1) as usize;
            if offset == 0 {
                return "error: offset must be >= 1".into();
            }
            let limit = args["limit"].as_u64().map(|n| n as usize).unwrap_or(usize::MAX);
            let selected: String = content.lines().skip(offset - 1).take(limit).collect::<Vec<_>>().join("\n");
            truncate(&selected, cap)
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
    if rt.events.is_none() {
        let mut err = StderrWriter;
        let _ = writeln!(err, "{}", question);
        return "error: no interactive user (headless)".into();
    }
    let mut asks = rt.asks.lock().unwrap();
    asks.insert(ctx.id.clone(), (Wait::Question, None));
    set_blocked(rt, &ctx.id, &question);
    if let Some(tx) = &rt.events {
        let _ = tx.send((ctx.id.clone(), EngineEvent::Status("blocked".into())));
    }
    loop {
        if cancel.load(Ordering::SeqCst) {
            asks.remove(&ctx.id);
            return crate::CANCELLED.into();
        }
        if let Some(WaitReply::Question(reply)) = asks.get(&ctx.id).and_then(|(_, d)| d.clone()) {
            asks.remove(&ctx.id);
            return reply;
        }
        asks = rt.ask_condvar.wait(asks).unwrap();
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
        state.agents.push(child.clone());
        if let Err(e) = save_state(&rt.state_dir, &state) {
            return format!("error: saving state: {}", e);
        }
        child
    };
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

fn tool_bash(args: &Value, cwd: &Path, cancel: &AtomicBool, cap: usize) -> String {
    let Some(command) = args["command"].as_str() else { return "error: missing command".into() };
    if let Some(reason) = bash_policy_violation(command) {
        return format!("error: bash file edits are blocked by tool policy ({}); use the edit or write tool for file changes (bash is for builds, tests, git and system commands).", reason);
    }
    let timeout_s = args["timeout_s"].as_f64().unwrap_or(60.0).clamp(0.1, 600.0);
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command).current_dir(cwd)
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
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx_o, rx_o) = mpsc::channel();
    let (tx_e, rx_e) = mpsc::channel();
    thread::spawn(move || { let mut b = Vec::new(); let _ = stdout.read_to_end(&mut b); let _ = tx_o.send(b); });
    thread::spawn(move || { let mut b = Vec::new(); let _ = stderr.read_to_end(&mut b); let _ = tx_e.send(b); });
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_s);
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            terminate_child(&mut child);
            break None;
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
    let mut output = String::from_utf8_lossy(&rx_o.recv().unwrap_or_default()).into_owned();
    output.push_str(&String::from_utf8_lossy(&rx_e.recv().unwrap_or_default()));
    let header = match status {
        Some(st) => format!("exit code: {}", st.code().unwrap_or(-1)),
        None if cancel.load(Ordering::SeqCst) => "cancelled".into(),
        None => format!("timed out after {}s", timeout_s),
    };
    format!("{}\n{}", header, truncate(&output, cap))
}

enum ShellTok {
    Word(String),
    Op(char),
}

fn allowed_redirect_target(target: &str) -> bool {
    matches!(target, "/dev/null" | "/dev/stdout" | "/dev/stderr")
}

fn shell_tokens(command: &str) -> Vec<ShellTok> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut active = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                active = true;
                if let Some(n) = chars.next() { cur.push(n); }
            }
            '\'' | '"' => {
                active = true;
                let q = c;
                while let Some(n) = chars.next() {
                    if n == q { break; }
                    if q == '"' && n == '\\' {
                        if let Some(e) = chars.next() { cur.push(e); }
                    } else { cur.push(n); }
                }
            }
            '#' if !active => {
                while chars.peek().is_some_and(|&n| n != '\n') { chars.next(); }
            }
            '<' => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
                toks.push(ShellTok::Op('<'));
                let mut count = 1;
                while chars.peek() == Some(&'<') { chars.next(); toks.push(ShellTok::Op('<')); count += 1; }
                if count == 2 {
                    while chars.peek().is_some_and(|c| c.is_whitespace() && *c != '\n') { chars.next(); }
                    let mut delim = String::new();
                    while let Some(&n) = chars.peek() {
                        if n == '\'' || n == '"' { chars.next(); continue; }
                        if n.is_whitespace() { break; }
                        delim.push(chars.next().unwrap());
                    }
                    if !delim.is_empty() {
                        loop {
                            match chars.next() {
                                None => break,
                                Some('\n') => {
                                    let mut line = String::new();
                                    while let Some(&n) = chars.peek() {
                                        if n == '\n' { chars.next(); break; }
                                        line.push(chars.next().unwrap());
                                    }
                                    let line = line.trim_end_matches('\r');
                                    if line == delim || line.trim_start_matches('\t') == delim { break; }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            '>' | '|' | '&' | ';' | '(' | ')' | '\n' => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
                toks.push(ShellTok::Op(c));
            }
            c if c.is_whitespace() => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
            }
            _ => { active = true; cur.push(c); }
        }
    }
    if active { toks.push(ShellTok::Word(cur)); }
    toks
}

fn redirect_violation(toks: &[ShellTok]) -> Option<&'static str> {
    for (i, tok) in toks.iter().enumerate() {
        if !matches!(tok, ShellTok::Op('>')) { continue; }
        let mut j = i + 1;
        if matches!(toks.get(j), Some(ShellTok::Op('&'))) {
            j += 1;
            if matches!(toks.get(j), Some(ShellTok::Word(fd)) if fd == "-" || fd.chars().all(|c| c.is_ascii_digit())) {
                continue;
            }
        }
        if matches!(toks.get(j), Some(ShellTok::Op('|'))) { j += 1; }
        if let Some(ShellTok::Word(target)) = toks.get(j) {
            if !target.is_empty() && !allowed_redirect_target(target) {
                return Some("output redirection");
            }
        }
    }
    None
}

fn inplace_flag(args: &[String]) -> bool {
    args.iter().any(|w| {
        if w == "--in-place" || w == "--inplace" { return true; }
        match w.strip_prefix('-') {
            Some(rest) if !rest.is_empty() && !rest.starts_with('-') => {
                rest.chars().take_while(|c| c.is_ascii_alphabetic()).any(|c| c == 'i')
            }
            _ => false,
        }
    })
}

fn command_violation(name: &str, args: &[String]) -> Option<&'static str> {
    match name {
        "tee" => Some("tee"),
        "sed" if inplace_flag(args) => Some("sed -i"),
        "perl" if inplace_flag(args) => Some("perl -i"),
        "ruby" if inplace_flag(args) => Some("ruby -i"),
        "dd" if args.iter().any(|a| a.strip_prefix("of=").is_some_and(|t| !allowed_redirect_target(t))) => Some("dd of="),
        "truncate" => Some("truncate"),
        _ => None,
    }
}

fn command_violations(toks: &[ShellTok]) -> Option<&'static str> {
    let mut cmd: Option<String> = None;
    let mut words: Vec<String> = Vec::new();
    for tok in toks {
        match tok {
            ShellTok::Word(w) => {
                if cmd.is_none() {
                    if w.contains('=') || w == "env" || w == "sudo" || w == "command" { continue; }
                    cmd = Some(Path::new(w).file_name().unwrap_or_default().to_string_lossy().into_owned());
                } else {
                    words.push(w.clone());
                }
            }
            ShellTok::Op(_) => {
                if let Some(name) = cmd.take() {
                    if let Some(reason) = command_violation(&name, &words) { return Some(reason); }
                }
                words.clear();
            }
        }
    }
    cmd.and_then(|name| command_violation(&name, &words))
}

pub fn bash_policy_violation(command: &str) -> Option<&'static str> {
    let toks = shell_tokens(command);
    redirect_violation(&toks).or_else(|| command_violations(&toks))
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    let char_count = s.chars().count();
    let line_count = s.lines().count();
    let char_omit = char_count.saturating_sub(max);
    let line_omit = line_count.saturating_sub(MAX_OUTPUT_LINES);
    if char_omit == 0 && line_omit == 0 {
        return s.to_string();
    }
    let marker = match (char_omit, line_omit) {
        (0, lines) => format!("... [truncated {} lines] ...", lines),
        (chars, 0) => format!("... [truncated {} chars] ...", chars),
        (chars, lines) => format!("... [truncated {} chars, {} lines] ...", chars, lines),
    };
    let (head_src, tail_src) = if line_omit > 0 {
        let lines: Vec<&str> = s.lines().collect();
        let head = lines[..MAX_OUTPUT_LINES * 3 / 4].join("\n");
        let tail = lines[lines.len() - MAX_OUTPUT_LINES / 4..].join("\n");
        (head, tail)
    } else {
        (s.to_string(), s.to_string())
    };
    let head: String = head_src.chars().take(max.saturating_mul(3) / 4).collect();
    let tail: String = tail_src.chars().skip(tail_src.chars().count().saturating_sub(max / 4)).collect();
    format!("{}\n{}\n{}", head, marker, tail)
}
