use super::{brief, land, lock, paths, registry, report, spawn, state_link, verify};
use paths::{OrdoError, OrdoPaths};
use registry::{Record, Registry};
use std::collections::{BTreeMap, HashSet};

pub const ORDO_USAGE: &str = concat!(
    "usage: ordust ordo [--state-dir DIR] <command> [args]\n",
    "commands:\n",
    "  status [--json]\n",
    "  start <role> <slug> [--task TEXT] [--scope JSON] [--acceptance-cmd CMD] [--acceptance-timeout N] [--worktree PATH]  (brief on stdin)\n",
    "  dispatch <role> <slug>  (brief on stdin; queues when busy)\n",
    "  report <role> <slug>  (report on stdin)\n",
    "  verify <slug> [--timeout N]\n",
    "  land <slug> [--commit MSG]\n",
    "  retire <slug>\n",
    "roles: angel, foreman, planner, researcher, reviewer, scout, worker\n",
    "environment: ORDUST_STATE_DIR (default ~/.local/state/ordust), ORDUST_ORDO_AGENT_BIN (spawn override)\n",
    "state: <state_dir>/ordo/ (registry.json, ordo.lock, land.lock, briefs/, out/, logs/, pending/, verify-cache.json)\n",
    "briefs: lands: and seam-owner: headers in first 10 lines; worker briefs require a fenced ## Verifiable check block"
);

fn parse_flags(args: Vec<String>) -> Result<(Option<String>, Vec<String>, BTreeMap<String, String>, HashSet<String>), OrdoError> {
    let mut state_dir = None;
    let mut pos = Vec::new();
    let mut opts = BTreeMap::new();
    let mut flags = HashSet::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--state-dir" => state_dir = Some(inline.or_else(|| it.next())
                .ok_or_else(|| OrdoError::new(2, "missing value for --state-dir"))?),
            "-h" | "--help" | "--json" => { flags.insert(flag); }
            f if f.starts_with("--") => {
                let value = inline.or_else(|| it.next())
                    .ok_or_else(|| OrdoError::new(2, format!("missing value for {}", f)))?;
                opts.insert(f.to_string(), value);
            }
            _ => pos.push(flag),
        }
    }
    Ok((state_dir, pos, opts, flags))
}

fn parse_u64(raw: Option<&String>, flag: &str) -> Result<Option<u64>, OrdoError> {
    match raw {
        Some(s) => s.parse::<u64>().map(Some)
            .map_err(|_| OrdoError::new(2, format!("invalid value for {}: expected an integer", flag))),
        None => Ok(None),
    }
}

fn get_arg<'a>(pos: &'a [String], idx: usize, what: &str) -> Result<&'a str, OrdoError> {
    pos.get(idx).map(String::as_str)
        .ok_or_else(|| OrdoError::new(2, format!("missing {}\n{}", what, ORDO_USAGE)))
}

fn caller_parent_id() -> Option<String> {
    std::env::var("ORDUST_AGENT_ID").ok().filter(|s| !s.trim().is_empty())
}

fn new_record(paths: &OrdoPaths, role: &str, slug: &str, opts: &BTreeMap<String, String>) -> Result<Record, OrdoError> {
    let worktree = registry::worktree_arg(paths, opts.get("--worktree").map(String::as_str))?;
    let timeout = parse_u64(opts.get("--acceptance-timeout"), "--acceptance-timeout")?;
    if let Some(t) = timeout {
        if t == 0 || t > registry::MAX_TIMEOUT_S {
            return Err(OrdoError::new(2, format!(
                "refusing: --acceptance-timeout must be an integer in 1..{}", registry::MAX_TIMEOUT_S)));
        }
    }
    if let Some(raw) = opts.get("--scope") {
        serde_json::from_str::<serde_json::Value>(raw)
            .map_err(|e| OrdoError::new(2, format!("invalid JSON for --scope: {}", e)))?;
    }
    let family = registry::family(role, slug);
    let mut rec = Record {
        family: family.clone(),
        name: family,
        role: role.to_string(),
        parent_id: caller_parent_id(),
        slug: slug.to_string(),
        status: "working".into(),
        stage: "working".into(),
        workspace: role.to_string(),
        worktree,
        task: opts.get("--task").cloned(),
        scope: opts.get("--scope").and_then(|s| serde_json::from_str(s).ok()),
        acceptance_cmd: opts.get("--acceptance-cmd").cloned(),
        acceptance_timeout: timeout,
        ..Record::default()
    };
    registry::touch(&mut rec);
    Ok(rec)
}

fn start(paths: &OrdoPaths, pos: &[String], opts: &BTreeMap<String, String>) -> Result<(), OrdoError> {
    let role = get_arg(pos, 1, "<role>")?;
    let slug = get_arg(pos, 2, "<slug>")?;
    registry::validate_role(role)?;
    registry::validate_slug(slug)?;
    let body = paths::read_stdin()?;
    brief::validate(&body, role)?;
    let key = registry::family(role, slug);
    let rec = new_record(paths, role, slug, opts)?;
    lock::with_lock(paths, || {
        let (mut reg, dirty) = lock::load_refreshed(paths)?;
        if dirty {
            registry::save(paths, &reg)?;
        }
        if reg.get(&key).is_some_and(|r| registry::is_busy(r, &key)) {
            return Err(OrdoError::new(1, format!("refusing: {} is already busy", key)));
        }
        brief::write_brief(paths, &key, &body)?;
        let mut rec = rec.clone();
        rec.brief = Some(paths.briefs().join(format!("{}.md", key)).to_string_lossy().into_owned());
        registry::touch(&mut rec);
        reg.insert(key.clone(), rec);
        registry::save(paths, &reg)
    })?;
    let pid = match spawn::spawn_agent(paths, &rec, &body) {
        Ok(pid) => pid,
        Err(e) => {
            let _ = lock::with_registry(paths, |reg| {
                reg.remove(&key);
                Ok(())
            });
            return Err(e);
        }
    };
    lock::with_registry(paths, |reg| {
        if let Some(rec) = reg.get_mut(&key) {
            if rec.pid.is_none() {
                rec.pid = Some(pid);
                registry::touch(rec);
            }
        }
        Ok(())
    })?;
    println!("started: {} pid {}", key, pid);
    Ok(())
}

fn dispatch(paths: &OrdoPaths, pos: &[String]) -> Result<(), OrdoError> {
    let role = get_arg(pos, 1, "<role>")?;
    let slug = get_arg(pos, 2, "<slug>")?;
    registry::validate_role(role)?;
    registry::validate_slug(slug)?;
    let body = paths::read_stdin()?;
    brief::validate(&body, role)?;
    let key = registry::family(role, slug);
    let rec = lock::with_lock(paths, || {
        let (mut reg, dirty) = lock::load_refreshed(paths)?;
        if dirty {
            registry::save(paths, &reg)?;
        }
        if reg.get(&key).is_some_and(|r| registry::is_busy(r, &key)) {
            let pending = spawn::queue_pending(paths, &key, &body)?;
            let rec = reg.entry(key.clone()).or_insert_with(|| {
                let mut r = Record {
                    family: key.clone(), name: key.clone(), role: role.to_string(),
                    parent_id: caller_parent_id(), slug: slug.to_string(),
                    status: "idle".into(), stage: "working".into(),
                    workspace: role.to_string(), worktree: std::env::current_dir()
                        .map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                    ..Record::default()
                };
                registry::touch(&mut r);
                r
            });
            rec.pending = Some(pending);
            registry::touch(rec);
            registry::save(paths, &reg)?;
            println!("queued: {}", key);
            return Ok(None);
        }
        brief::write_brief(paths, &key, &body)?;
        let mut rec = reg.remove(&key).unwrap_or_else(|| {
            let mut r = Record {
                family: key.clone(), name: key.clone(), role: role.to_string(),
                parent_id: caller_parent_id(), slug: slug.to_string(),
                workspace: role.to_string(),
                worktree: std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                ..Record::default()
            };
            registry::touch(&mut r);
            r
        });
        rec.status = "working".into();
        rec.stage = "working".into();
        rec.brief = Some(paths.briefs().join(format!("{}.md", key)).to_string_lossy().into_owned());
        rec.pending = None;
        registry::touch(&mut rec);
        reg.insert(key.clone(), rec.clone());
        registry::save(paths, &reg)?;
        Ok(Some(rec))
    })?;
    let Some(rec) = rec else { return Ok(()) };
    let pid = match spawn::spawn_agent(paths, &rec, &body) {
        Ok(pid) => pid,
        Err(e) => {
            let _ = lock::with_registry(paths, |reg| {
                if let Some(cur) = reg.get_mut(&key) {
                    if cur.pid.is_none() && cur.status == "working" {
                        cur.status = "idle".into();
                        cur.stage = "idle".into();
                        cur.pending = None;
                        registry::touch(cur);
                    }
                }
                Ok(())
            });
            return Err(e);
        }
    };
    lock::with_registry(paths, |reg| {
        if let Some(cur) = reg.get_mut(&key) {
            if cur.pid.is_none() {
                cur.pid = Some(pid);
                registry::touch(cur);
            }
        }
        Ok(())
    })?;
    println!("dispatched: {} pid {}", key, pid);
    Ok(())
}

fn status(paths: &OrdoPaths, flags: &HashSet<String>) -> Result<(), OrdoError> {
    spawn::promote_all(paths)?;
    let reg: Registry = lock::with_lock(paths, || {
        let (reg, dirty) = lock::load_refreshed(paths)?;
        if dirty {
            registry::save(paths, &reg)?;
        }
        Ok(reg)
    })?;
    if flags.contains("--json") {
        println!("{}", serde_json::to_string_pretty(&reg)
            .map_err(|e| OrdoError::new(1, format!("serialize registry: {}", e)))?);
    } else if reg.is_empty() {
        println!("status: no records");
    } else {
        for (key, rec) in &reg {
            println!("{}\t{}\t{}\t-\t{}\t{}", key, rec.name, rec.status, rec.stage, rec.worktree);
        }
    }
    Ok(())
}

fn retire(paths: &OrdoPaths, pos: &[String]) -> Result<(), OrdoError> {
    let slug = get_arg(pos, 1, "<slug>")?;
    registry::validate_slug(slug)?;
    let key = lock::with_registry(paths, |reg| {
        let key = registry::find_key(reg, slug)
            .ok_or_else(|| OrdoError::new(1, format!("no such slug: {}", slug)))?;
        if let Some(pid) = reg.get(&key).and_then(|r| r.pid) {
            if registry::pid_matches(pid, &key) {
                #[cfg(unix)]
                {
                    let _ = std::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()]).status();
                }
                state_link::wait_for_pid_exit(Some(pid), &key);
            }
        }
        if let Some(rec) = reg.get_mut(&key) {
            rec.pid = None;
            rec.pending = None;
            rec.status = "idle".into();
            rec.stage = "retired".into();
            rec.retired = Some(paths::iso());
            registry::touch(rec);
        }
        println!("{} -> retired", key);
        Ok(key)
    })?;
    let removed = state_link::remove_family(paths, &key)?;
    if removed > 0 {
        println!("state.json: removed {} agent record(s) for {}", removed, key);
    }
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<(), OrdoError> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", ORDO_USAGE);
        return Ok(());
    }
    let (state_dir, pos, opts, flags) = parse_flags(args)?;
    let root = state_dir.map(std::path::PathBuf::from).unwrap_or_else(crate::default_state_dir);
    let paths = OrdoPaths::new(&root);
    let cmd = get_arg(&pos, 0, "<command>")?;
    paths.ensure()?;
    match cmd {
        "status" => status(&paths, &flags),
        "start" => start(&paths, &pos, &opts),
        "dispatch" => dispatch(&paths, &pos),
        "report" => {
            let role = get_arg(&pos, 1, "<role>")?;
            let slug = get_arg(&pos, 2, "<slug>")?;
            let body = paths::read_stdin()?;
            report::cmd_report(&paths, role, slug, &body)?;
            spawn::promote_all(&paths)?;
            Ok(())
        }
        "verify" => {
            let slug = get_arg(&pos, 1, "<slug>")?;
            verify::cmd_verify(&paths, slug, parse_u64(opts.get("--timeout"), "--timeout")?)
        }
        "land" => {
            let slug = get_arg(&pos, 1, "<slug>")?;
            land::cmd_land(&paths, slug, opts.get("--commit").cloned())
        }
        "retire" => retire(&paths, &pos),
        _ => Err(OrdoError::new(2, format!("unknown ordo command: {}\n{}", cmd, ORDO_USAGE))),
    }
}
