use ordust::config::{parse_args, resolve, USAGE};
use ordust::{format_tree, gui_main, load_state, run_root, run_root_json, StderrWriter};
use std::env;
use std::io::{self, Read, Write};

fn main() {
    if let Err(e) = try_main() {
        eprintln!("ordust: {}", e);
        std::process::exit(1);
    }
}

fn try_main() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (state_dir, stripped) = ordust::cli::strip_state_dir(&args);
    if stripped.first().map(String::as_str) == Some("ordo") {
        if stripped.iter().any(|a| a == "-h" || a == "--help") {
            println!("{}", ordust::orchestration::ORDO_USAGE);
            return Ok(());
        }
        let mut ordo_args = Vec::new();
        if let Some(dir) = state_dir {
            ordo_args.push("--state-dir".into());
            ordo_args.push(dir.display().to_string());
        }
        ordo_args.extend(stripped[1..].iter().cloned());
        if let Err(e) = ordust::orchestration::cli::run(ordo_args) {
            eprintln!("ordust ordo: {}", e.message);
            std::process::exit(e.code);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", USAGE);
        return Ok(());
    }
    match stripped.first().map(String::as_str) {
        Some("rebuild") => return try_rebuild(&stripped[1..], state_dir),
        Some("reload") => return try_reload(&stripped[1..], state_dir),
        _ => {}
    }
    if ordust::cli::is_command(&args) {
        return ordust::cli::run(args);
    }
    let mut args = args.into_iter();
    let first = args.next();
    match first.as_deref() {
        Some("run") => try_run(args),
        Some("tree") => try_tree(args),
        Some("gui") => try_gui(args),
        _ => try_gui(first.into_iter().chain(args)),
    }
}

fn try_rebuild(tail: &[String], state_dir: Option<std::path::PathBuf>) -> Result<(), String> {
    let mut debug = false;
    let mut reload = false;
    for arg in tail {
        match arg.as_str() {
            "--debug" => debug = true,
            "--reload" => reload = true,
            other => return Err(format!("unknown argument: {}\n{}", other, USAGE)),
        }
    }
    ordust::rebuild::run_rebuild(debug)?;
    if reload {
        let dir = ordust::cli::resolve_state_dir(state_dir);
        let data = ordust::rebuild::request_reload(&dir, false)?;
        println!("{}", ordust::cli::format_result(&data));
    }
    Ok(())
}

fn try_reload(tail: &[String], state_dir: Option<std::path::PathBuf>) -> Result<(), String> {
    let mut force = false;
    for arg in tail {
        match arg.as_str() {
            "--force" => force = true,
            other => return Err(format!("unknown argument: {}\n{}", other, USAGE)),
        }
    }
    let dir = ordust::cli::resolve_state_dir(state_dir);
    let data = ordust::rebuild::request_reload(&dir, force)?;
    println!("{}", ordust::cli::format_result(&data));
    Ok(())
}

fn try_run(args: impl Iterator<Item = String>) -> Result<(), String> {
    let (overrides, name) = parse_args(args, true)?;
    let json = overrides.json;
    let profile = overrides.profile.clone();
    let mut resolved = resolve(overrides, &env::vars().collect())?;
    if let Some(profile) = profile {
        if profile != "angel" {
            if let Some(text) = ordust::profiles::resolve_profile(&profile, &std::env::current_dir().unwrap_or_default()) {
                if !resolved.config.system_prompt.is_empty() {
                    resolved.config.system_prompt.push_str("\n\n");
                }
                resolved.config.system_prompt.push_str(&format!("## Role profile: {}\n{}", profile, text));
            }
        }
    }
    let mut brief = String::new();
    io::stdin().read_to_string(&mut brief).map_err(|e| format!("cannot read brief from stdin: {}", e))?;
    let agent_name = name.as_deref().unwrap_or("root");
    if json {
        let value = run_root_json(&resolved.config, &brief, agent_name, &resolved.state_dir);
        match value.get("ok").and_then(|v| v.as_bool()) {
            Some(true) => {
                println!("{}", serde_json::to_string(&value).map_err(|e| format!("serialize json: {}", e))?);
                return Ok(());
            }
            _ => {
                println!("{}", serde_json::to_string(&value).map_err(|e| format!("serialize json: {}", e))?);
                return Err(value.get("error").and_then(|v| v.as_str()).unwrap_or("run failed").to_string());
            }
        }
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut err = StderrWriter;
    run_root(&resolved.config, &brief, agent_name, &resolved.state_dir, &mut out, &mut err)?;
    let _ = out.flush();
    Ok(())
}

fn try_tree(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut state_dir = None;
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--state-dir" => state_dir = Some(inline.or_else(|| args.next())
                .ok_or_else(|| "missing value for --state-dir".to_string())?),
            _ => return Err(format!("unknown argument: {}\n{}", flag, USAGE)),
        }
    }
    let state_dir = state_dir.map(std::path::PathBuf::from).unwrap_or_else(ordust::default_state_dir);
    let state = load_state(&state_dir)?;
    let text = format_tree(&state);
    if !text.is_empty() {
        println!("{}", text);
    }
    Ok(())
}

fn try_gui(args: impl Iterator<Item = String>) -> Result<(), String> {
    let (overrides, _) = parse_args(args, false)?;
    let resolved = resolve(overrides, &env::vars().collect())?;
    gui_main(resolved.config, resolved.state_dir)
}
