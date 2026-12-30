use super::runtime::{self, OrdoError};
use crate::state::{agent_ref, load_state};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const ORDO_USAGE: &str = concat!(
    "usage: ordo [--state-dir DIR] agent <actor-ref> <command> [args]\n",
    "commands:\n",
    "  agent <actor-ref> spawn <name> <profile> [--cwd PATH]\n",
    "  agent <actor-ref> message <target-ref> [text]  (stdin if omitted or -)\n",
    "  agent <actor-ref> pause <target-ref>\n",
    "  agent <actor-ref> resume <target-ref>\n",
    "  agent <actor-ref> retire <target-ref> [--recursive]\n",
    "  agent list [--json]\n",
    "refs: <name>:<NN> (e.g. angel:01, worker-compact-pi:01)\n",
    "state: <state_dir>/state.json (agents), <state_dir>/ordo/logs/<name>-<NN>.log (run logs), <state_dir>/ordo/paused/ (pause flags)\n",
    "environment: ORDUST_STATE_DIR (default ~/.local/state/ordust), ORDUST_ORDO_AGENT_BIN (spawn override)\n"
);

fn arg_at<'a>(args: &'a [String], idx: usize, what: &str) -> Result<&'a str, OrdoError> {
    args.get(idx).map(String::as_str)
        .ok_or_else(|| OrdoError::new(2, format!("missing {}\n{}", what, ORDO_USAGE)))
}

fn read_stdin() -> Result<String, OrdoError> {
    let mut body = String::new();
    std::io::stdin().read_to_string(&mut body)
        .map_err(|e| OrdoError::new(2, format!("cannot read stdin: {}", e)))?;
    Ok(body)
}

fn parse_flags(args: Vec<String>) -> Result<(Option<PathBuf>, Vec<String>, HashSet<String>, Option<String>), OrdoError> {
    let mut state_dir = None;
    let mut cwd = None;
    let mut pos = Vec::new();
    let mut flags = HashSet::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--state-dir" => state_dir = Some(PathBuf::from(inline.or_else(|| it.next())
                .ok_or_else(|| OrdoError::new(2, "missing value for --state-dir"))?)),
            "--cwd" => cwd = Some(inline.or_else(|| it.next())
                .ok_or_else(|| OrdoError::new(2, "missing value for --cwd"))?),
            "-h" | "--help" | "--json" | "--recursive" => { flags.insert(flag); }
            f if f.starts_with("--") => return Err(OrdoError::new(2, format!("unknown flag: {}\n{}", f, ORDO_USAGE))),
            _ => pos.push(flag),
        }
    }
    Ok((state_dir, pos, flags, cwd))
}

pub fn run(args: Vec<String>) -> Result<(), OrdoError> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", ORDO_USAGE);
        return Ok(());
    }
    let (state_dir, pos, flags, cwd) = parse_flags(args)?;
    let root = state_dir.unwrap_or_else(crate::default_state_dir);
    let cmd = arg_at(&pos, 0, "<command>")?;
    if cmd != "agent" {
        return Err(OrdoError::new(2, format!("unknown ordo command: {}\n{}", cmd, ORDO_USAGE)));
    }
    let sub = arg_at(&pos, 1, "<agent|list>")?;
    if sub == "list" {
        let state = load_state(&root).map_err(|e| OrdoError::new(1, e))?;
        if flags.contains("--json") {
            let rows: Vec<serde_json::Value> = state.agents.iter().map(|a| serde_json::json!({
                "ref": agent_ref(a),
                "id": a.id,
                "status": a.status,
                "profile": a.profile,
                "parent": a.parent_id.as_deref().and_then(|id| state.agents.iter().find(|p| p.id == id).map(agent_ref)),
                "cwd": a.cwd,
                "queue": a.queue.len(),
            })).collect();
            println!("{}", serde_json::to_string_pretty(&rows).map_err(|e| OrdoError::new(1, e.to_string()))?);
        } else if state.agents.is_empty() {
            println!("no agents");
        } else {
            for a in &state.agents {
                let parent = a.parent_id.as_deref()
                    .and_then(|id| state.agents.iter().find(|p| p.id == id))
                    .map(agent_ref).unwrap_or_else(|| "-".into());
                println!("{}\t{}\t{}\t{}\t{}", agent_ref(a), a.status, a.profile, parent, a.cwd);
            }
        }
        return Ok(());
    }
    let actor = sub;
    let op = arg_at(&pos, 2, "<spawn|message|pause|resume|retire>")?;
    match op {
        "spawn" => {
            let name = arg_at(&pos, 3, "<name>")?;
            let profile = arg_at(&pos, 4, "<profile>")?;
            let child = runtime::spawn_agent(&root, actor, name, profile, cwd.as_deref().map(Path::new))?;
            println!("spawned: {} [idle] parent {}", agent_ref(&child), actor);
        }
        "message" => {
            let target = arg_at(&pos, 3, "<target-ref>")?;
            let rest = &pos[4..];
            let body = if rest.is_empty() || (rest.len() == 1 && rest[0] == "-") {
                read_stdin()?
            } else {
                rest.join(" ")
            };
            println!("{}", runtime::message(&root, actor, target, &body)?);
        }
        "pause" | "resume" | "retire" => {
            let target = arg_at(&pos, 3, "<target-ref>")?;
            let out = match op {
                "pause" => runtime::pause(&root, actor, target)?,
                "resume" => runtime::resume(&root, actor, target)?,
                _ => runtime::retire(&root, actor, target, flags.contains("--recursive"))?,
            };
            println!("{}", out);
        }
        _ => return Err(OrdoError::new(2, format!("unknown agent command: {}\n{}", op, ORDO_USAGE))),
    }
    Ok(())
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(args) {
        eprintln!("ordo: {}", e.message);
        std::process::exit(e.code);
    }
}
