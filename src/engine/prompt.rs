use crate::types::{AgentCtx, Runtime};
use std::fs;
use std::path::Path;

pub(crate) const MAX_SECTION_CHARS: usize = 16 * 1024;
const MAX_ORDO_CHARS: usize = 8 * 1024;
const MAX_SKILL_DESC: usize = 160;
const MAX_CATALOG_ENTRIES: usize = 100;
const ROLES: &[&str] = &["angel", "foreman", "planner", "worker", "reviewer", "scout", "researcher"];
const SKILLS_INSTRUCTION: &str = "Skills are preloaded/listed above. Do NOT search the filesystem (find /, ls -la ~, grep -r over home) for skills, profiles, or instructions; read only the listed path if needed.";

pub(crate) fn role_from_name(name: &str) -> Option<&'static str> {
    let prefix = name.split('-').next()?;
    ROLES.iter().copied().find(|r| *r == prefix)
}

fn read_capped(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let text: String = raw.chars().take(MAX_SECTION_CHARS).collect();
    (!text.trim().is_empty()).then_some(text.trim_end().to_string())
}

fn split_frontmatter(raw: &str) -> (&str, &str) {
    let Some((first, rest)) = raw.split_once('\n') else { return ("", raw) };
    if first.trim() != "---" {
        return ("", raw);
    }
    match rest.split_once("\n---") {
        Some((fm, body)) => (fm, body),
        None => ("", raw),
    }
}

fn frontmatter_field(fm: &str, key: &str) -> Option<String> {
    for line in fm.lines() {
        if let Some(raw) = line.trim().strip_prefix(key) {
            let val = raw.trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                let capped: String = val.chars().take(MAX_SKILL_DESC).collect();
                return Some(capped);
            }
        }
    }
    None
}

fn first_heading(body: &str) -> Option<String> {
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if !t.starts_with('#') {
            return None;
        }
        let heading = t.trim_start_matches('#').trim();
        if !heading.is_empty() {
            let capped: String = heading.chars().take(MAX_SKILL_DESC).collect();
            return Some(capped);
        }
        return None;
    }
    None
}

fn catalog_section(dir: &Path) -> String {
    let mut items: Vec<(String, String)> = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(path.join("SKILL.md")) else { continue };
            let (fm, body) = split_frontmatter(&raw);
            let fallback = entry.file_name().to_string_lossy().into_owned();
            let name = frontmatter_field(fm, "name:").unwrap_or_else(|| fallback.clone());
            let desc = frontmatter_field(fm, "description:")
                .or_else(|| first_heading(body))
                .unwrap_or_default();
            items.push((name, desc));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.truncate(MAX_CATALOG_ENTRIES);
    let lines: Vec<String> = items.into_iter()
        .map(|(name, desc)| if desc.is_empty() { format!("- {}", name) } else { format!("- {} — {}", name, desc) })
        .collect();
    let list = if lines.is_empty() { "(none)".to_string() } else { lines.join("\n") };
    format!("## Available skills\n{}\n{}", list, SKILLS_INSTRUCTION)
}

fn ordo_section(dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(dir.join("ordo-orchestration/SKILL.md")).ok()?;
    let (_, body) = split_frontmatter(&raw);
    let capped: String = body.chars().take(MAX_ORDO_CHARS).collect();
    let body = capped.trim_end();
    (!body.is_empty()).then(|| format!("## Loaded skill: ordo-orchestration\n{}", body))
}

pub(crate) fn compose_system_prompt(rt: &Runtime, ctx: &AgentCtx) -> String {
    let mut sections = Vec::new();
    let base = rt.config.system_prompt.trim();
    if !base.is_empty() {
        sections.push(base.to_string());
    }
    let ordo_agents = rt.config.skills_dir.join("ordo-orchestration/agents");
    if let Some(role) = role_from_name(&ctx.name) {
        let file = format!("{}.md", role);
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let local = ctx.cwd.join(".ordust/agents").join(&file);
        let global = Path::new(&home).join(".config/ordust/agents").join(&file);
        if let Some(text) = read_capped(&local)
            .or_else(|| read_capped(&global))
            .or_else(|| read_capped(&ordo_agents.join(&file)))
        {
            sections.push(format!("## Role profile: {}\n{}", role, text));
        }
    }
    sections.push(catalog_section(&rt.config.skills_dir));
    if let Some(text) = ordo_section(&rt.config.skills_dir) {
        sections.push(text);
    }
    let ws_prompt = rt.state.lock().unwrap().workspaces.iter()
        .find(|w| w.id == ctx.workspace)
        .and_then(|w| w.system_prompt.clone());
    if let Some(text) = ws_prompt.filter(|s| !s.trim().is_empty()) {
        let capped: String = text.chars().take(MAX_SECTION_CHARS).collect();
        sections.push(format!("## Workspace system prompt\n{}", capped.trim_end()));
    }
    if let Some(text) = read_capped(&ctx.cwd.join("AGENTS.md")) {
        sections.push(format!("## Project AGENTS.md\n{}", text));
    }
    sections.join("\n\n")
}
