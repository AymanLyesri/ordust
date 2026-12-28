pub mod credential;

use crate::{parse_pricing, Config, PermissionMode, DEFAULT_ACCEPTANCE_TIMEOUT_S, DEFAULT_BASE_URL, DEFAULT_CONTEXT_CAP, DEFAULT_MAX_RETRIES, DEFAULT_MAX_SESSION_TOKENS, DEFAULT_MAX_TURNS, DEFAULT_REQUEST_TIMEOUT_S, DEFAULT_RETRY_BASE_MS, DEFAULT_TOOL_OUTPUT_CAP, HARD_MAX_TOOL_OUTPUT_BYTES};
use credential::{expand_tilde, Credential};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const USAGE: &str = concat!(
    "usage: ordust [--state-dir DIR] [--system-prompt-file PATH] [--model M] [--provider P] [--context-cap N] [--max-turns N] [--max-retries N] [--retry-base-ms N] [--request-timeout-s N] [--acceptance-timeout-s N] [--tool-output-cap N] [--max-session-tokens N] [--max-cost-usd X] [--permission-mode MODE] (default: GUI) | ordust gui [same flags] | ordust run [--name NAME] [--profile PROFILE] [--json] [same flags] | ordust tree [--state-dir DIR] | ordust ordo [--state-dir DIR] <status|start|dispatch|report|verify|land|retire>\n",
    "ordo: ordust ordo status [--json] | start <role> <slug> [flags] < brief.md | dispatch <role> <slug> < brief.md | report <role> <slug> < report.md | verify <slug> [--timeout N] | land <slug> [--commit MSG] | retire <slug>; roles: angel, foreman, planner, researcher, reviewer, scout, worker; state: <state_dir>/ordo/; ORDUST_ORDO_AGENT_BIN overrides spawned agent\n",
    "read: ordust sessions [--state-dir DIR] [--agent ID] [--json] | ordust messages <agent> [--limit N] [--json] | ordust workspaces [--json] | ordust agents [--json] | ordust info [--json] | ordust profiles [--json]\n",
    "write: ordust send <agent> <prompt> | ordust profile <agent> [name] | ordust model <agent> <model|default> | ordust workspace add|rename|remove | ordust session new|use|rename|delete (all accept --state-dir DIR before or after subcommand)\n",
    "self: ordust rebuild [--debug] [--reload] [--state-dir DIR] | ordust reload [--force] [--state-dir DIR]; Rust cannot hot-patch process memory: rebuild replaces the binary, reload re-execs the GUI with same args/env preserving state/session/UI prefs; non-force waits for idle, --force interrupts active turns; ORDUST_CARGO_BIN, ORDUST_SOURCE_DIR, ORDUST_RELOAD_BIN\n",
    "backtest: ordust backtest [TASK_FILE] [--timeout SECONDS] [--dry-run] [--json] [--pi-bin PATH] [--ordust-bin PATH] [--model provider/model[:level]] [--thinking LEVEL] [--scratch DIR]; compares one plain pi arm vs one ordust angel arm on the bundled page.md task (assets/benchmark/page.md) with objective polling, usage/cost metrics and JSON/human report; env ORDUST_BACKTEST_PI_BIN, ORDUST_BACKTEST_ORDUST_BIN, ORDUST_BACKTEST_PRICE_DIR\n",
    "config: ${ORDUST_CONFIG:-~/.config/ordust/config.json} (JSON keys: base_url, api_key, model, provider, tool_output_cap, max_session_tokens, max_cost_usd, system_prompt_file, context_cap, max_turns, max_retries, retry_base_ms, request_timeout_s, acceptance_timeout_s, state_dir, headers, credential_file, permission_mode, worktree_root, editor_cmd, notifications, pricing, fallback_models)\n",
    "precedence: CLI flag > environment (OPENAI_BASE_URL, OPENAI_API_KEY, ORDUST_MODEL, ORDUST_PROVIDER, ORDUST_TOOL_OUTPUT_CAP, ORDUST_MAX_SESSION_TOKENS, ORDUST_MAX_COST_USD, ORDUST_STATE_DIR, ORDUST_MAX_RETRIES, ORDUST_RETRY_BASE_MS, ORDUST_REQUEST_TIMEOUT_S, ORDUST_ACCEPTANCE_TIMEOUT_S, ORDUST_PERMISSION_MODE) > config file > default"
);

#[derive(Clone, Debug, Default)]
pub struct CliOverrides {
    pub permission_mode: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub system_prompt_file: Option<String>,
    pub context_cap: Option<usize>,
    pub max_turns: Option<usize>,
    pub max_retries: Option<usize>,
    pub retry_base_ms: Option<u64>,
    pub request_timeout_s: Option<u64>,
    pub acceptance_timeout_s: Option<u64>,
    pub tool_output_cap: Option<usize>,
    pub max_session_tokens: Option<u64>,
    pub max_cost_usd: Option<f64>,
    pub state_dir: Option<PathBuf>,
    pub profile: Option<String>,
    pub json: bool,
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub config: Config,
    pub state_dir: PathBuf,
}

#[derive(Deserialize, Default)]
struct ConfigFile {
    base_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    tool_output_cap: Option<usize>,
    max_session_tokens: Option<u64>,
    max_cost_usd: Option<f64>,
    system_prompt_file: Option<String>,
    context_cap: Option<usize>,
    max_turns: Option<usize>,
    max_retries: Option<usize>,
    retry_base_ms: Option<u64>,
    request_timeout_s: Option<u64>,
    acceptance_timeout_s: Option<u64>,
    state_dir: Option<String>,
    headers: Option<Value>,
    credential_file: Option<String>,
    permission_mode: Option<String>,
    worktree_root: Option<String>,
    editor_cmd: Option<String>,
    notifications: Option<bool>,
    pricing: Option<Value>,
    fallback_models: Option<Value>,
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

fn parse_nonneg_usize(inline: Option<String>, args: &mut impl Iterator<Item = String>, flag: &str) -> Result<usize, String> {
    let raw = take_value(inline, args, flag)?;
    raw.parse().map_err(|_| format!("invalid value for {}: expected a non-negative integer", flag))
}

pub fn parse_args(
    args: impl IntoIterator<Item = String>,
    allow_name: bool,
) -> Result<(CliOverrides, Option<String>), String> {
    let mut overrides = CliOverrides::default();
    let mut name = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg, None),
        };
        match flag.as_str() {
            "--name" if allow_name => name = Some(take_value(inline, &mut args, &flag)?),
            "--profile" if allow_name => {
                let raw = take_value(inline, &mut args, &flag)?;
                if !crate::profiles::is_known_profile(&raw) {
                    return Err(format!("invalid value for {}: unknown profile {}", flag, raw.trim()));
                }
                overrides.profile = Some(raw.trim().to_ascii_lowercase());
            }
            "--json" if allow_name => overrides.json = true,
            "--state-dir" => overrides.state_dir = Some(PathBuf::from(take_value(inline, &mut args, &flag)?)),
            "--model" => overrides.model = Some(take_value(inline, &mut args, &flag)?),
            "--provider" => overrides.provider = Some(take_value(inline, &mut args, &flag)?),
            "--system-prompt-file" => overrides.system_prompt_file = Some(take_value(inline, &mut args, &flag)?),
            "--context-cap" => overrides.context_cap = Some(parse_usize(inline, &mut args, &flag)?),
            "--max-turns" => overrides.max_turns = Some(parse_usize(inline, &mut args, &flag)?),
            "--max-retries" => overrides.max_retries = Some(parse_usize(inline, &mut args, &flag)?),
            "--retry-base-ms" => overrides.retry_base_ms = Some(parse_usize(inline, &mut args, &flag)? as u64),
            "--request-timeout-s" => overrides.request_timeout_s = Some(parse_usize(inline, &mut args, &flag)? as u64),
            "--acceptance-timeout-s" => overrides.acceptance_timeout_s = Some(parse_usize(inline, &mut args, &flag)? as u64),
            "--tool-output-cap" => overrides.tool_output_cap = Some(parse_usize(inline, &mut args, &flag)?),
            "--max-session-tokens" => overrides.max_session_tokens = Some(parse_nonneg_usize(inline, &mut args, &flag)? as u64),
            "--max-cost-usd" => {
                let raw = take_value(inline, &mut args, &flag)?;
                let n: f64 = raw.trim().parse().map_err(|_| format!("invalid value for {}: expected a non-negative number", flag))?;
                if !n.is_finite() || n < 0.0 {
                    return Err(format!("invalid value for {}: expected a non-negative number", flag));
                }
                overrides.max_cost_usd = Some(n);
            }
            "--permission-mode" => {
                let raw = take_value(inline, &mut args, &flag)?;
                PermissionMode::parse(&raw).map_err(|e| format!("invalid value for {}: {}", flag, e))?;
                overrides.permission_mode = Some(raw);
            }
            _ => return Err(format!("unknown argument: {}\n{}", flag, USAGE)),
        }
    }
    Ok((overrides, name))
}

pub fn resolve(overrides: CliOverrides, env: &HashMap<String, String>) -> Result<Resolved, String> {
    let home = PathBuf::from(env.get("HOME").map(String::as_str).unwrap_or("."));
    let config_path = env.get("ORDUST_CONFIG")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/ordust/config.json"));
    let file: ConfigFile = match fs::read_to_string(&config_path) {
        Ok(raw) if raw.trim().is_empty() => ConfigFile::default(),
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|e| format!("cannot parse config file {}: {}", config_path.display(), e))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => ConfigFile::default(),
        Err(e) => return Err(format!("cannot read config file {}: {}", config_path.display(), e)),
    };
    warn_if_world_readable(&config_path, "config file");
    let path = config_path.display();
    let headers = match file.headers.unwrap_or(Value::Null) {
        Value::Null => HashMap::new(),
        Value::Object(map) => map.into_iter().map(|(k, v)| match v {
            Value::String(s) => Ok((k, s)),
            _ => Err(format!("invalid \"headers\" in config file {}: values must be strings", path)),
        }).collect::<Result<HashMap<String, String>, String>>()?,
        _ => return Err(format!("invalid \"headers\" in config file {}: expected an object of strings", path)),
    };
    let positive = |v: Option<usize>, key: &str| match v {
        Some(0) => Err(format!("invalid \"{}\" in config file {}: expected a positive integer", key, path)),
        other => Ok(other),
    };
    let non_empty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    let env_val = |key: &str| env.get(key).and_then(|v| if v.trim().is_empty() { None } else { Some(v.clone()) });
    let explicit_cap = overrides.context_cap.or(positive(file.context_cap, "context_cap")?);
    let context_cap_explicit = explicit_cap.is_some();
    let context_cap = explicit_cap.unwrap_or(DEFAULT_CONTEXT_CAP);
    let max_turns = overrides.max_turns.or(positive(file.max_turns, "max_turns")?).unwrap_or(DEFAULT_MAX_TURNS);
    let positive_u64 = |env_key: &str, file_key: &str, file_val: Option<u64>| -> Result<Option<u64>, String> {
        let from_env = match env_val(env_key).as_deref() {
            Some(s) => {
                let n: u64 = s.parse().map_err(|_| format!("invalid \"{}\" in environment {}: expected a positive integer", file_key, env_key))?;
                if n == 0 {
                    return Err(format!("invalid \"{}\" in environment {}: expected a positive integer", file_key, env_key));
                }
                Some(n)
            }
            None => None,
        };
        match (from_env, file_val) {
            (Some(n), _) => Ok(Some(n)),
            (None, Some(0)) => Err(format!("invalid \"{}\" in config file {}: expected a positive integer", file_key, path)),
            (None, other) => Ok(other),
        }
    };
    let nonneg_u64 = |env_key: &str, file_key: &str, file_val: Option<u64>| -> Result<Option<u64>, String> {
        let from_env = match env_val(env_key).as_deref() {
            Some(s) => Some(s.parse().map_err(|_| format!("invalid \"{}\" in environment {}: expected a non-negative integer", file_key, env_key))?),
            None => None,
        };
        Ok(from_env.or(file_val))
    };
    let max_retries = overrides.max_retries
        .map(|n| n as u64)
        .or(positive_u64("ORDUST_MAX_RETRIES", "max_retries", file.max_retries.map(|n| n as u64))?)
        .unwrap_or(DEFAULT_MAX_RETRIES as u64) as usize;
    let retry_base_ms = overrides.retry_base_ms
        .or(positive_u64("ORDUST_RETRY_BASE_MS", "retry_base_ms", file.retry_base_ms)?)
        .unwrap_or(DEFAULT_RETRY_BASE_MS);
    let request_timeout_s = overrides.request_timeout_s
        .or(positive_u64("ORDUST_REQUEST_TIMEOUT_S", "request_timeout_s", file.request_timeout_s)?)
        .unwrap_or(DEFAULT_REQUEST_TIMEOUT_S);
    let acceptance_timeout_s = overrides.acceptance_timeout_s
        .or(positive_u64("ORDUST_ACCEPTANCE_TIMEOUT_S", "acceptance_timeout_s", file.acceptance_timeout_s)?)
        .unwrap_or(DEFAULT_ACCEPTANCE_TIMEOUT_S);
    let tool_output_cap = overrides.tool_output_cap
        .map(|n| n as u64)
        .or(positive_u64("ORDUST_TOOL_OUTPUT_CAP", "tool_output_cap", file.tool_output_cap.map(|n| n as u64))?)
        .unwrap_or(DEFAULT_TOOL_OUTPUT_CAP as u64);
    if tool_output_cap == 0 || tool_output_cap > HARD_MAX_TOOL_OUTPUT_BYTES as u64 {
        return Err(format!("tool_output_cap must be between 1 and {} bytes (CLI --tool-output-cap, env ORDUST_TOOL_OUTPUT_CAP, or JSON tool_output_cap)", HARD_MAX_TOOL_OUTPUT_BYTES));
    }
    let tool_output_cap = tool_output_cap as usize;
    let max_session_tokens = overrides.max_session_tokens
        .or(nonneg_u64("ORDUST_MAX_SESSION_TOKENS", "max_session_tokens", file.max_session_tokens)?)
        .unwrap_or(DEFAULT_MAX_SESSION_TOKENS);
    let (api_key, credential): (String, Option<Credential>) = match non_empty(file.credential_file) {
        Some(raw) => {
            let cred_path = expand_tilde(&raw, &home);
            let cred = Credential::from_file(&cred_path)?;
            warn_if_world_readable(&cred_path, "credential file");
            let api_key = cred.access().to_string();
            (api_key, Some(cred))
        }
        None => {
            let key = env_val("OPENAI_API_KEY").or_else(|| non_empty(file.api_key))
                .ok_or_else(|| format!("missing API key: set OPENAI_API_KEY or \"api_key\" in {}", path))?;
            (key, None)
        }
    };
    let model = non_empty(overrides.model)
        .or_else(|| env_val("ORDUST_MODEL"))
        .or_else(|| non_empty(file.model))
        .ok_or_else(|| format!("missing model: pass --model, set ORDUST_MODEL, or set \"model\" in {}", path))?;
    let base_url = env_val("OPENAI_BASE_URL")
        .or_else(|| non_empty(file.base_url))
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
    validate_base_url(&base_url).map_err(|e| format!("invalid \"base_url\": {} (set OPENAI_BASE_URL or \"base_url\" in {})", e, path))?;
    let provider = non_empty(overrides.provider)
        .or_else(|| env_val("ORDUST_PROVIDER"))
        .or_else(|| non_empty(file.provider));
    let state_dir = overrides.state_dir
        .or_else(|| env_val("ORDUST_STATE_DIR").map(PathBuf::from))
        .or_else(|| non_empty(file.state_dir).map(PathBuf::from))
        .unwrap_or_else(|| home.join(".local/state/ordust"));
    let system_prompt = match overrides.system_prompt_file.or_else(|| non_empty(file.system_prompt_file)) {
        Some(p) => fs::read_to_string(&p).map_err(|e| format!("cannot read system prompt file {}: {}", p, e))?,
        None => String::new(),
    };
    let cli_mode = match overrides.permission_mode.as_deref() {
        Some(raw) => Some(PermissionMode::parse(raw)
            .map_err(|e| format!("invalid value for --permission-mode: {}", e))?),
        None => None,
    };
    let env_mode = match env_val("ORDUST_PERMISSION_MODE").as_deref() {
        Some(raw) => Some(PermissionMode::parse(raw)
            .map_err(|e| format!("invalid \"ORDUST_PERMISSION_MODE\" in environment: {}", e))?),
        None => None,
    };
    let file_mode = match non_empty(file.permission_mode).as_deref() {
        Some(raw) => Some(PermissionMode::parse(raw)
            .map_err(|e| format!("invalid \"permission_mode\" in config file {}: {}", path, e))?),
        None => None,
    };
    let permission_mode = cli_mode.or(env_mode).or(file_mode).unwrap_or_default();
    let worktree_root = non_empty(file.worktree_root)
        .map(|raw| expand_tilde(&raw, &home))
        .unwrap_or_else(|| home.join(".worktrees"));
    let editor_cmd = non_empty(file.editor_cmd);
    let notifications = file.notifications.unwrap_or(true);
    let pricing = parse_pricing(file.pricing.as_ref(), &path.to_string())?;
    let max_cost_usd = match overrides.max_cost_usd {
        Some(v) => Some(v),
        None => match env_val("ORDUST_MAX_COST_USD") {
            Some(raw) => Some(raw.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0)
                .ok_or_else(|| "invalid \"ORDUST_MAX_COST_USD\" in environment: expected a non-negative number".to_string())?),
            None => match file.max_cost_usd {
                Some(v) if v.is_finite() && v >= 0.0 => Some(v),
                Some(_) => return Err(format!("invalid \"max_cost_usd\" in config file {}: expected a non-negative number", path)),
                None => None,
            },
        },
    };
    let fallback_models = parse_fallbacks(file.fallback_models, &home, &path.to_string())?;
    Ok(Resolved {
        config: Config { permission_mode, base_url, api_key, model, provider, tool_output_cap, max_session_tokens, system_prompt, context_cap, context_cap_explicit, max_turns, max_retries, retry_base_ms, request_timeout_s, acceptance_timeout_s, headers, credential: Arc::new(Mutex::new(credential)), worktree_root, editor_cmd, notifications, pricing, fallback_models, max_cost_usd },
        state_dir,
    })
}

pub fn derive_provider(base_url: &str, override_provider: Option<&str>) -> String {
    if let Some(name) = override_provider.map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    let host = base_url.split_once("://").map(|(_, rest)| rest).unwrap_or(base_url);
    let host = host.split('/').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
    let mut host = host.as_str();
    for prefix in ["api.", "www.", "inference."] {
        if let Some(rest) = host.strip_prefix(prefix) {
            host = rest;
        }
    }
    let label = host.split('.').next().unwrap_or("").trim();
    let valid = !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if valid { label.to_string() } else { "openai".to_string() }
}

pub fn validate_base_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if raw.is_empty() || trimmed != raw {
        return Err("expected an http:// or https:// URL without surrounding whitespace".into());
    }
    let rest = trimmed.strip_prefix("https://").or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| "expected an http:// or https:// URL".to_string())?;
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL must not contain whitespace or control characters".into());
    }
    let host = rest.split('/').next().unwrap_or("").rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("");
    if host.is_empty() {
        return Err("expected a host name after the scheme".into());
    }
    Ok(())
}

pub fn is_world_readable(path: &PathBuf) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).map(|m| m.permissions().mode() & 0o004 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

pub fn warn_if_world_readable(path: &PathBuf, label: &str) {
    if is_world_readable(path) {
        eprintln!("warning: {} {} is world-readable; chmod 600 to protect secrets", label, path.display());
    }
}

fn parse_fallbacks(value: Option<Value>, home: &std::path::Path, path: &str) -> Result<Vec<crate::types::FallbackModel>, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let Some(entries) = value.as_array() else {
        return Err(format!("invalid \"fallback_models\" in config file {}: expected an array", path));
    };
    let mut out = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let Some(obj) = entry.as_object() else {
            return Err(format!("invalid \"fallback_models[{}]\" in config file {}: expected an object", i, path));
        };
        let non_empty = |key: &str| obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let model = non_empty("model")
            .ok_or_else(|| format!("invalid \"fallback_models[{}]\" in config file {}: missing non-empty \"model\"", i, path))?
            .to_string();
        let base_url = non_empty("base_url")
            .ok_or_else(|| format!("invalid \"fallback_models[{}]\" in config file {}: missing non-empty \"base_url\"", i, path))?
            .to_string();
        validate_base_url(&base_url)
            .map_err(|e| format!("invalid \"fallback_models[{}].base_url\" in config file {}: {}", i, path, e))?;
        let headers = match obj.get("headers") {
            None | Some(Value::Null) => HashMap::new(),
            Some(Value::Object(map)) => map.iter().map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), s.clone())),
                _ => Err(format!("invalid \"fallback_models[{}].headers\" in config file {}: values must be strings", i, path)),
            }).collect::<Result<HashMap<String, String>, String>>()?,
            Some(_) => return Err(format!("invalid \"fallback_models[{}].headers\" in config file {}: expected an object of strings", i, path)),
        };
        let (api_key, credential) = match non_empty("credential_file") {
            Some(raw) => {
                let cred_path = expand_tilde(raw, home);
                let cred = Credential::from_file(&cred_path)
                    .map_err(|e| format!("invalid \"fallback_models[{}].credential_file\" in config file {}: {}", i, path, e))?;
                warn_if_world_readable(&cred_path, "credential file");
                (None, Some(cred))
            }
            None => {
                let key = non_empty("api_key")
                    .ok_or_else(|| format!("invalid \"fallback_models[{}]\" in config file {}: missing \"api_key\" or \"credential_file\"", i, path))?;
                (Some(key.to_string()), None)
            }
        };
        let provider = non_empty("provider").map(str::to_string);
        out.push(crate::types::FallbackModel { provider, base_url, model, api_key, headers, credential: Arc::new(Mutex::new(credential)) });
    }
    Ok(out)
}
