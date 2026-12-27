use crate::types::{AgentCtx, Runtime};
use std::fs;
use std::path::Path;

pub(crate) const MAX_SECTION_CHARS: usize = 16 * 1024;
const ROLES: &[&str] = &["angel", "foreman", "planner", "worker", "reviewer", "scout"];

pub(crate) fn role_from_name(name: &str) -> Option<&'static str> {
    let prefix = name.split('-').next()?;
    ROLES.iter().copied().find(|r| *r == prefix)
}

fn read_capped(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let text: String = raw.chars().take(MAX_SECTION_CHARS).collect();
    (!text.trim().is_empty()).then_some(text.trim_end().to_string())
}

pub(crate) fn compose_system_prompt(rt: &Runtime, ctx: &AgentCtx) -> String {
    let mut sections = Vec::new();
    let base = rt.config.system_prompt.trim();
    if !base.is_empty() {
        sections.push(base.to_string());
    }
    if let Some(role) = role_from_name(&ctx.name) {
        let file = format!("{}.md", role);
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let local = ctx.cwd.join(".ordust/agents").join(&file);
        let global = Path::new(&home).join(".config/ordust/agents").join(&file);
        if let Some(text) = read_capped(&local).or_else(|| read_capped(&global)) {
            sections.push(format!("## Role profile: {}\n{}", role, text));
        }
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
