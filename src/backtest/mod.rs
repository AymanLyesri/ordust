pub mod metrics;
pub mod report;
pub mod runner;
pub mod task;

pub use metrics::{aggregate, collect_ordust_sessions, collect_plain_sessions, Agg, BacktestCost, BacktestUsage, ModelMetrics, SessionMetrics};
pub use runner::{run_objective, ArmOutcome, ArmPlan};
pub use task::{load_task, objective_cmd};

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

pub const BACKTEST_USAGE: &str = "usage: ordust backtest [TASK_FILE] [--timeout SECONDS] [--dry-run] [--json] [--pi-bin PATH] [--ordust-bin PATH] [--model provider/model[:level]] [--thinking LEVEL] [--scratch DIR] [--state-dir DIR]";

#[derive(Clone, Debug)]
pub struct Options {
    pub task: Option<String>,
    pub timeout_s: u64,
    pub dry_run: bool,
    pub json: bool,
    pub pi_bin: Option<String>,
    pub ordust_bin: Option<String>,
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub scratch: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BacktestPlan {
    pub task_file: String,
    pub scratch_root: String,
    pub timeout_s: u64,
    pub prompt: String,
    pub ordust_prompt: String,
    pub plain: ArmPlan,
    pub ordust: ArmPlan,
}

pub fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut opts = Options {
        task: None, timeout_s: task::DEFAULT_TIMEOUT_S, dry_run: false, json: false,
        pi_bin: None, ordust_bin: None, model: None, thinking: None, scratch: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline.clone().or_else(|| iter.next().cloned())
                .ok_or_else(|| format!("missing value for {}", name))
        };
        match flag.as_str() {
            "--timeout" => {
                let raw = value("--timeout")?;
                opts.timeout_s = raw.parse::<u64>().ok().filter(|v| *v > 0)
                    .ok_or_else(|| format!("timeout must be a positive integer seconds, got '{}'", raw))?;
            }
            "--dry-run" => opts.dry_run = true,
            "--json" => opts.json = true,
            "--pi-bin" => opts.pi_bin = Some(value("--pi-bin")?),
            "--ordust-bin" => opts.ordust_bin = Some(value("--ordust-bin")?),
            "--model" => opts.model = Some(value("--model")?),
            "--thinking" => opts.thinking = Some(value("--thinking")?),
            "--scratch" => opts.scratch = Some(PathBuf::from(value("--scratch")?)),
            other if other.starts_with('-') => return Err(format!("unknown argument: {}", other)),
            other => {
                if opts.task.is_some() { return Err(format!("unexpected argument: {}", other)); }
                opts.task = Some(other.to_string());
            }
        }
    }
    Ok(opts)
}

fn prompt_cue(text: &str) -> String {
    format!("{}\n\nFollow the orchestration procedure (ORCHESTRATION.md is already loaded).\n",
        text.trim_end_matches('\n'))
}

pub fn build_plan(opts: &Options, task_file: &str, task_text: &str, objective: Option<&str>,
    scratch: &Path, pi_bin: &str, ordust_bin: &str, model_spec: &str, thinking: &str) -> Result<BacktestPlan, String> {
    let (model_ref, _) = task::parse_model_ref(model_spec)?;
    let root = scratch.to_path_buf();
    let plain_cwd = root.join("plain");
    let plain_sessions = root.join("plain-sessions");
    let mut plain_argv = vec![
        pi_bin.to_string(), "-p".into(), "--mode".into(), "json".into(),
        "--no-extensions".into(), "--no-skills".into(),
        "--session-dir".into(), plain_sessions.display().to_string(),
        "--name".into(), "bench-plain".into(),
    ];
    for ext in task::provider_extensions() {
        plain_argv.push("-e".into());
        plain_argv.push(ext);
    }
    plain_argv.extend(["--model".into(), model_ref.clone(), "--thinking".into(), thinking.to_string(), task_text.to_string()]);
    let ordust_cwd = root.join("ordust");
    let ordust_state = root.join("ordust-state");
    let mut ordust_argv = vec![
        ordust_bin.to_string(), "run".into(), "--name".into(), "angel-bench".into(),
        "--profile".into(), "angel".into(), "--state-dir".into(), ordust_state.display().to_string(),
    ];
    if opts.model.is_some() {
        ordust_argv.push("--model".into());
        ordust_argv.push(model_ref);
    }
    let objective_cmd = objective_cmd(&plain_cwd.display().to_string(), objective);
    Ok(BacktestPlan {
        task_file: task_file.to_string(),
        scratch_root: root.display().to_string(),
        timeout_s: opts.timeout_s,
        prompt: task_text.to_string(),
        ordust_prompt: prompt_cue(task_text),
        plain: ArmPlan {
            cwd: plain_cwd.display().to_string(),
            session_dir: Some(plain_sessions.display().to_string()),
            state_dir: None,
            log: root.join("plain.log").display().to_string(),
            argv: plain_argv,
            stdin_prompt: None,
            objective_cmd: objective_cmd.clone(),
        },
        ordust: ArmPlan {
            cwd: ordust_cwd.display().to_string(),
            session_dir: None,
            state_dir: Some(ordust_state.display().to_string()),
            log: root.join("ordust.log").display().to_string(),
            argv: ordust_argv,
            stdin_prompt: Some(prompt_cue(task_text)),
            objective_cmd,
        },
    })
}

fn fresh_scratch(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        fs::create_dir_all(&path).map_err(|e| format!("create scratch {}: {}", path.display(), e))?;
        return Ok(path);
    }
    let base = std::env::temp_dir();
    let pid = std::process::id();
    for attempt in 0..1000 {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0);
        let candidate = base.join(format!("ordust-backtest-{}-{:x}", pid, nanos ^ attempt));
        match fs::create_dir(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create scratch: {}", e)),
        }
    }
    Err("cannot create a unique scratch directory".into())
}

pub fn run(args: &[String]) -> i32 {
    let opts = match parse_args(args) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("ordust backtest: {}\n{}", e, BACKTEST_USAGE);
            return 2;
        }
    };
    let (task_file, task_text, objective) = match load_task(opts.task.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ordust backtest: {}", e);
            return 2;
        }
    };
    let (default_model, default_level) = task::angel_default_model();
    let model_spec = opts.model.clone().unwrap_or_else(|| format!("{}:{}", default_model, default_level));
    let (model_ref, level) = match task::parse_model_ref(&model_spec) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ordust backtest: {}", e);
            return 2;
        }
    };
    let thinking = opts.thinking.clone().unwrap_or(level);
    let pi_bin = opts.pi_bin.clone().unwrap_or_else(task::default_pi_bin);
    let ordust_bin = match opts.ordust_bin.clone() {
        Some(bin) => bin,
        None => match std::env::current_exe() {
            Ok(path) => path.display().to_string(),
            Err(e) => {
                eprintln!("ordust backtest: cannot locate current executable: {}", e);
                return 2;
            }
        }
    };
    if opts.dry_run {
        let display_scratch = opts.scratch.clone()
            .unwrap_or_else(|| PathBuf::from("/tmp/ordust-backtest-XXXXXX"));
        let plan = match build_plan(&opts, &task_file, &task_text, objective.as_deref(),
            &display_scratch, &pi_bin, &ordust_bin, &model_spec, &thinking) {
            Ok(plan) => plan,
            Err(e) => { eprintln!("ordust backtest: {}", e); return 2; }
        };
        report::print_dry_run(&plan, opts.json);
        return 0;
    }
    let scratch = match fresh_scratch(opts.scratch.clone()) {
        Ok(dir) => dir,
        Err(e) => { eprintln!("ordust backtest: {}", e); return 2; }
    };
    let plan = match build_plan(&opts, &task_file, &task_text, objective.as_deref(),
        &scratch, &pi_bin, &ordust_bin, &model_spec, &thinking) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("ordust backtest: {} (scratch root kept: {})", e, scratch.display());
            return 2;
        }
    };
    let progress = |msg: &str| { if opts.json { eprintln!("{}", msg); } else { println!("{}", msg); } };
    progress(&format!("scratch root: {}", plan.scratch_root));
    let _ = model_ref;
    let price_dir = std::env::var("ORDUST_BACKTEST_PRICE_DIR").ok().map(PathBuf::from);
    progress("running plain arm...");
    let plain = match runner::run_arm(&plan.plain, plan.timeout_s, price_dir.as_deref(), false, None) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ordust backtest: plain arm failed: {} (scratch root kept: {})", e, scratch.display());
            return 2;
        }
    };
    progress(&format!("plain arm: {} ({})", plain.status, plain.stop_reason));
    progress("running ordust arm...");
    let ordust = match runner::run_arm(&plan.ordust, plan.timeout_s, price_dir.as_deref(), true, Some(&model_ref)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ordust backtest: ordust arm failed: {} (scratch root kept: {})", e, scratch.display());
            return 2;
        }
    };
    progress(&format!("ordust arm: {} ({})", ordust.status, ordust.stop_reason));
    report::print_report(&plan, &plain, &ordust, opts.json);
    if plain.objective_pass || ordust.objective_pass { 0 } else { 1 }
}
