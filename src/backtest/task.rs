use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_TIMEOUT_S: u64 = 1200;
pub const BUNDLED_TASK_NAME: &str = "assets/benchmark/page.md";
pub const BUNDLED_TASK: &str = include_str!("../../assets/benchmark/page.md");
const ANGEL_PROFILE: &str = include_str!("../../assets/ordo/agents/angel.md");
const URL_PATTERN: &str = r#"(src|href)="http|url[(]http|@import"#;

pub fn objective_block(text: &str) -> Result<Option<String>, String> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.trim() != "## Objective" { continue; }
        let mut start = i + 1;
        while start < lines.len() && lines[start].trim().is_empty() { start += 1; }
        if start == lines.len() || !lines[start].trim_start().starts_with("```") {
            return Err("task file Objective block is missing fenced code block".into());
        }
        let mut body = Vec::new();
        for l in &lines[start + 1..] {
            if l.trim().starts_with("```") {
                let block = body.join("\n").trim_matches('\n').to_string();
                if block.trim().is_empty() {
                    return Err("task file Objective block is empty".into());
                }
                return Ok(Some(block));
            }
            body.push(*l);
        }
        return Err("task file Objective block is missing fenced code block".into());
    }
    Ok(None)
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

pub fn load_task(raw: Option<&str>) -> Result<(String, String, Option<String>), String> {
    let (path, text) = match raw {
        None => (BUNDLED_TASK_NAME.to_string(), BUNDLED_TASK.to_string()),
        Some(raw) => {
            let path = expand_tilde(raw);
            if !path.exists() {
                return Err(format!("task file not found: {}", raw));
            }
            if !path.is_file() {
                return Err(format!("task file is not a regular file: {}", raw));
            }
            let text = fs::read_to_string(&path)
                .map_err(|e| format!("cannot read task file {}: {}", raw, e))?;
            if text.trim().is_empty() {
                return Err(format!("task file is empty: {}", raw));
            }
            (path.canonicalize().unwrap_or(path).display().to_string(), text)
        }
    };
    let objective = objective_block(&text)?;
    Ok((path, text, objective))
}

pub fn objective_cmd(_cwd: &str, custom: Option<&str>) -> String {
    match custom {
        None => format!("test -s index.html && ! grep -Eq '{}' index.html", URL_PATTERN),
        Some(block) => format!(
            "while IFS= read -r line; do [ -n \"$line\" ] || continue; eval \"$line\" || exit $?; done <<'ORQ_BENCH_OBJECTIVE_EOF'\n{}\nORQ_BENCH_OBJECTIVE_EOF",
            block),
    }
}

pub fn parse_model_ref(spec: &str) -> Result<(String, String), String> {
    let (model, level) = match spec.rsplit_once(':') {
        Some((m, l)) if !l.is_empty() && !l.contains('/') => (m, l.to_string()),
        _ => (spec, "medium".to_string()),
    };
    if model.trim().is_empty() {
        return Err("model must not be empty".into());
    }
    Ok((model.to_string(), level))
}

pub fn angel_default_model() -> (String, String) {
    for line in ANGEL_PROFILE.lines() {
        if let Some(rest) = line.strip_prefix("models:") {
            if let Some(first) = rest.split_whitespace().next() {
                return parse_model_ref(first).unwrap_or_else(|_| (first.to_string(), "medium".into()));
            }
        }
    }
    ("opencode-go/deepseek-v4.1-flash".into(), "medium".into())
}

pub fn provider_extensions() -> Vec<String> {
    let agent_dir = std::env::var("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| expand_tilde("~/.pi/agent"));
    let raw = match fs::read_to_string(agent_dir.join("settings.json")) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    value.get("extensions").and_then(|v| v.as_array())
        .map(|entries| entries.iter().filter_map(|e| e.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

pub fn default_pi_bin() -> String {
    if let Ok(bin) = std::env::var("ORDUST_BACKTEST_PI_BIN") {
        if !bin.trim().is_empty() { return bin; }
    }
    if which("pi") { return "pi".into(); }
    if which("pi-bolt") { return "pi-bolt".into(); }
    "pi".into()
}

fn which(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| {
        let candidate = Path::new(&dir).join(name);
        candidate.is_file() && is_executable(&candidate)
    })
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}
