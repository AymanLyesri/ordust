use ordust::{default_state_dir, format_tree, load_state, run_root, tui_main, Config, StderrWriter, DEFAULT_BASE_URL, DEFAULT_CONTEXT_CAP, DEFAULT_MAX_TURNS};
use std::env;
use std::fs;
use std::io::{self, Read, Write};

fn main() {
    if let Err(e) = try_main() {
        eprintln!("ordust: {}", e);
        std::process::exit(1);
    }
}

fn take_value(inline: Option<String>, args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    inline.or_else(|| args.next()).ok_or_else(|| format!("missing value for {}", flag))
}

fn parse_usize(inline: Option<String>, args: &mut impl Iterator<Item = String>, flag: &str) -> Result<usize, String> {
    let raw = take_value(inline, args, flag)?;
    let n: usize = raw.parse().map_err(|_| format!("invalid value for {}: expected a positive integer", flag))?;
    if n == 0 {
        return Err(format!("invalid value for {}: expected a positive integer", flag));
    }
    Ok(n)
}

fn try_main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("run") => try_run(args),
        Some("tree") => try_tree(args),
        Some("tui") => try_tui(args),
        _ => Err("usage: ordust run [--name NAME] [--state-dir DIR] [--system-prompt-file PATH] [--model M] [--context-cap N] [--max-turns N] | ordust tree [--state-dir DIR] | ordust tui [--state-dir DIR]".into()),
    }
}

fn try_run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut model = None;
    let mut system_prompt_file = None;
    let mut name = None;
    let mut state_dir = None;
    let mut context_cap = DEFAULT_CONTEXT_CAP;
    let mut max_turns = DEFAULT_MAX_TURNS;
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--name" => name = Some(take_value(inline, &mut args, &flag)?),
            "--state-dir" => state_dir = Some(take_value(inline, &mut args, &flag)?),
            "--model" => model = Some(take_value(inline, &mut args, &flag)?),
            "--system-prompt-file" => system_prompt_file = Some(take_value(inline, &mut args, &flag)?),
            "--context-cap" => context_cap = parse_usize(inline, &mut args, &flag)?,
            "--max-turns" => max_turns = parse_usize(inline, &mut args, &flag)?,
            _ => return Err(format!("unknown argument: {}", flag)),
        }
    }
    let api_key = env::var("OPENAI_API_KEY")
        .map_err(|_| "missing OPENAI_API_KEY environment variable".to_string())?;
    let model = model
        .or_else(|| env::var("ORDUST_MODEL").ok())
        .filter(|m| !m.trim().is_empty())
        .ok_or_else(|| "missing model: set ORDUST_MODEL or pass --model".to_string())?;
    let base_url = env::var("OPENAI_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string());
    let system_prompt = match system_prompt_file {
        Some(p) => fs::read_to_string(&p).map_err(|e| format!("cannot read system prompt file {}: {}", p, e))?,
        None => String::new(),
    };
    let mut brief = String::new();
    io::stdin().read_to_string(&mut brief).map_err(|e| format!("cannot read brief from stdin: {}", e))?;
    let config = Config { base_url, api_key, model, system_prompt, context_cap, max_turns };
    let state_dir = state_dir.map(std::path::PathBuf::from).unwrap_or_else(default_state_dir);
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut err = StderrWriter;
    run_root(&config, &brief, name.as_deref().unwrap_or("root"), &state_dir, &mut out, &mut err)?;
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
            "--state-dir" => state_dir = Some(take_value(inline, &mut args, &flag)?),
            _ => return Err(format!("unknown argument: {}", flag)),
        }
    }
    let state_dir = state_dir.map(std::path::PathBuf::from).unwrap_or_else(default_state_dir);
    let state = load_state(&state_dir)?;
    let text = format_tree(&state);
    if !text.is_empty() {
        println!("{}", text);
    }
    Ok(())
}

fn try_tui(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut state_dir = None;
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--state-dir" => state_dir = Some(take_value(inline, &mut args, &flag)?),
            _ => return Err(format!("unknown argument: {}", flag)),
        }
    }
    tui_main(state_dir.map(std::path::PathBuf::from).unwrap_or_else(default_state_dir))
}
