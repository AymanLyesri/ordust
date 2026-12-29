use crate::profiles;
use crate::types::{AgentCtx, Runtime};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub(crate) const MAX_SECTION_CHARS: usize = 16 * 1024;

fn cap_section(header: &str, body: &str) -> Option<String> {
    let budget = MAX_SECTION_CHARS.saturating_sub(header.chars().count() + 1);
    let text: String = body.chars().take(budget).collect();
    (!text.trim().is_empty()).then_some(format!("{}\n{}", header, text.trim_end()))
}

fn cap_str(raw: &str) -> Option<String> {
    let text: String = raw.chars().take(MAX_SECTION_CHARS).collect();
    (!text.trim().is_empty()).then_some(text.trim_end().to_string())
}

fn read_capped(path: &Path) -> Option<String> {
    cap_str(&fs::read_to_string(path).ok()?)
}

pub(crate) fn compose_system_prompt(rt: &Runtime, ctx: &AgentCtx) -> String {
    let mut sections = Vec::new();
    let (system_text, system_source) = profiles::system_asset_with_cwd(&ctx.cwd);
    if let Some(section) = cap_str(&format!("{}\nsource: {}", system_text.trim(), system_source)) {
        sections.push(section);
    }
    let base = rt.config.system_prompt.trim();
    if !base.is_empty() {
        sections.push(base.to_string());
    }
    if let Some((text, source)) = profiles::ordo_core_with_source("SKILL.md") {
        if let Some(section) = cap_section("## Ordo skill", &format!("source: {}\n{}", source, text)) {
            sections.push(section);
        }
    }
    if let Some((text, source)) = profiles::ordo_core_with_source("AGENTS.md") {
        if let Some(section) = cap_section("## Ordo agents", &format!("source: {}\n{}", source, text)) {
            sections.push(section);
        }
    }
    if let Some((text, source)) = profiles::universal_skill_with_source() {
        if let Some(section) = cap_section(&format!("## Skill: {}", profiles::UNIVERSAL_SKILL),
            &format!("source: {}\n{}", source, text)) {
            sections.push(section);
        }
    }
    let profile = if ctx.profile.trim().is_empty() { profiles::DEFAULT_PROFILE } else { ctx.profile.as_str() };
    if let Some((text, source)) = profiles::resolve_profile_with_source(profile, &ctx.cwd) {
        let info = profiles::profile_info_from(&text);
        let header = format!("## Role profile: {} (source: {})", profile, source);
        if let Some(section) = cap_section(&header, &text) {
            sections.push(section);
        }
        let mut seen = HashSet::new();
        for skill in info.skills {
            if !seen.insert(skill.clone()) {
                continue;
            }
            if let Some((body, skill_source)) = profiles::resolve_skill_with_source(&skill) {
                if let Some(section) = cap_section(&format!("## Skill: {}", skill),
                    &format!("source: {}\n{}", skill_source, body)) {
                    sections.push(section);
                }
            }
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
