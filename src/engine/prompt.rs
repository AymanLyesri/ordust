use crate::profiles;
use crate::types::{AgentCtx, Runtime};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub(crate) const MAX_SECTION_CHARS: usize = 16 * 1024;

pub(crate) const TOOL_USE_POLICY: &str = "## Tool use policy\nUse dedicated tools instead of bash for file operations and search:\n- Read files with `read` (never cat/head/tail/sed -n/less).\n- Modify an existing file with `edit` using exact old/new text (never sed -i, perl/ruby -i, tee, shell redirection, or python/node inline file writes).\n- Create or overwrite a file with `write` (never cat >, printf >, echo >, tee).\n- Search files with `grep` and `glob` (never shell grep/rg/find).\n- Use `bash` only for builds, tests, git, package managers, running scripts/processes, and operations with no dedicated tool (mkdir/cp/mv/rm/etc).\n- If a dedicated tool fails, fix or retry it instead of falling back to bash; verify edits with read/grep/tests.";

fn cap_str(raw: &str) -> Option<String> {
    let text: String = raw.chars().take(MAX_SECTION_CHARS).collect();
    (!text.trim().is_empty()).then_some(text.trim_end().to_string())
}

fn read_capped(path: &Path) -> Option<String> {
    cap_str(&fs::read_to_string(path).ok()?)
}

pub(crate) fn compose_system_prompt(rt: &Runtime, ctx: &AgentCtx) -> String {
    let mut sections = Vec::new();
    let base = rt.config.system_prompt.trim();
    if !base.is_empty() {
        sections.push(base.to_string());
    }
    sections.push(TOOL_USE_POLICY.to_string());
    if let Some(text) = profiles::ordo_core("SKILL.md").and_then(|s| cap_str(&s)) {
        sections.push(format!("## Ordo skill\n{}", text));
    }
    if let Some(text) = profiles::ordo_core("AGENTS.md").and_then(|s| cap_str(&s)) {
        sections.push(format!("## Ordo agents\n{}", text));
    }
    let profile = if ctx.profile.trim().is_empty() { profiles::DEFAULT_PROFILE } else { ctx.profile.as_str() };
    if let Some(text) = profiles::resolve_profile(profile, &ctx.cwd).and_then(|s| cap_str(&s)) {
        let info = profiles::profile_info_from(&text);
        sections.push(format!("## Role profile: {}\n{}", profile, text));
        let mut seen = HashSet::new();
        for skill in info.skills {
            if !seen.insert(skill.clone()) {
                continue;
            }
            if let Some(body) = profiles::resolve_skill(&skill).and_then(|s| cap_str(&s)) {
                sections.push(format!("## Skill: {}\n{}", skill, body));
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
