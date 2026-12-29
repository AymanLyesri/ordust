use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_PROFILE: &str = "angel";
pub const UNIVERSAL_SKILL: &str = "ordust";
pub const KNOWN_PROFILES: &[&str] = &["angel", "foreman", "planner", "researcher", "reviewer", "scout", "worker"];

pub const SYSTEM_ASSET: &str = include_str!("../assets/SYSTEM.md");
pub const SYSTEM_SOURCE: &str = "assets/SYSTEM.md";
pub const SYSTEM_CWD_TOKEN: &str = "{{CWD}}";

pub fn system_asset_with_cwd(cwd: &Path) -> (String, String) {
    (SYSTEM_ASSET.replace(SYSTEM_CWD_TOKEN, &cwd.display().to_string()), SYSTEM_SOURCE.to_string())
}

const ORDO_CORE: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../assets/ordo/SKILL.md")),
    ("AGENTS.md", include_str!("../assets/ordo/AGENTS.md")),
];

const PROFILE_BUNDLES: &[(&str, &str)] = &[
    ("angel", include_str!("../assets/ordo/agents/angel.md")),
    ("foreman", include_str!("../assets/ordo/agents/foreman.md")),
    ("planner", include_str!("../assets/ordo/agents/planner.md")),
    ("researcher", include_str!("../assets/ordo/agents/researcher.md")),
    ("reviewer", include_str!("../assets/ordo/agents/reviewer.md")),
    ("scout", include_str!("../assets/ordo/agents/scout.md")),
    ("worker", include_str!("../assets/ordo/agents/worker.md")),
];

const SKILL_BUNDLES: &[(&str, &str)] = &[
    ("ordust", include_str!("../assets/ordo/skills/ordust/SKILL.md")),
    ("ponytail", include_str!("../assets/ordo/skills/ponytail/SKILL.md")),
];

#[derive(Clone, Debug, Default)]
pub struct ProfileInfo {
    pub description: String,
    pub model: Option<String>,
    pub subagents: Vec<String>,
    pub skills: Vec<String>,
}

pub fn home_dir() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."))
}

pub fn is_known_profile(profile: &str) -> bool {
    let lower = profile.trim().to_ascii_lowercase();
    KNOWN_PROFILES.contains(&lower.as_str())
}

pub fn infer_role(name: &str) -> Option<&'static str> {
    let prefix = name.split('-').next()?.to_ascii_lowercase();
    KNOWN_PROFILES.iter().copied().find(|p| *p == prefix)
}

fn read_override(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    (!raw.trim().is_empty()).then_some(raw)
}

pub fn ordo_core_with_source(name: &str) -> Option<(String, String)> {
    ORDO_CORE.iter().find(|(n, _)| *n == name)
        .map(|(_, text)| ((*text).to_string(), format!("assets/ordo/{}", name)))
}

pub fn ordo_core(name: &str) -> Option<String> {
    ordo_core_with_source(name).map(|(text, _)| text)
}

pub fn ordo_core_source(name: &str) -> Option<String> {
    ordo_core_with_source(name).map(|(_, source)| source)
}

pub fn resolve_profile_with_source(profile: &str, cwd: &Path) -> Option<(String, String)> {
    let lower = profile.trim().to_ascii_lowercase();
    let file = format!("{}.md", lower);
    let home = home_dir();
    for dir in [cwd.join(".ordust/agents"), home.join(".config/ordust/agents")] {
        let path = dir.join(&file);
        if let Some(text) = read_override(&path) {
            return Some((text, path.display().to_string()));
        }
    }
    PROFILE_BUNDLES.iter().find(|(n, _)| *n == lower)
        .map(|(_, text)| ((*text).to_string(), format!("assets/ordo/agents/{}", file)))
}

pub fn resolve_profile(profile: &str, cwd: &Path) -> Option<String> {
    resolve_profile_with_source(profile, cwd).map(|(text, _)| text)
}

pub fn resolve_profile_source(profile: &str, cwd: &Path) -> Option<String> {
    resolve_profile_with_source(profile, cwd).map(|(_, source)| source)
}

pub fn universal_skill_with_source() -> Option<(String, String)> {
    resolve_skill_with_source(UNIVERSAL_SKILL)
}

pub fn resolve_skill_with_source(skill: &str) -> Option<(String, String)> {
    let lower = skill.trim().to_ascii_lowercase();
    if lower != "ordo-orchestration" && lower != UNIVERSAL_SKILL {
        let path = home_dir().join(".agents/skills").join(&lower).join("SKILL.md");
        if let Some(text) = read_override(&path) {
            return Some((text, path.display().to_string()));
        }
    }
    SKILL_BUNDLES.iter().find(|(n, _)| *n == lower)
        .map(|(_, text)| ((*text).to_string(), format!("assets/ordo/skills/{}/SKILL.md", lower)))
}

pub fn resolve_skill(skill: &str) -> Option<String> {
    resolve_skill_with_source(skill).map(|(text, _)| text)
}

pub fn resolve_skill_source(skill: &str) -> Option<String> {
    resolve_skill_with_source(skill).map(|(_, source)| source)
}

pub fn parse_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "none")
        .collect()
}

pub fn frontmatter_field(text: &str, key: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(value) = trimmed.strip_prefix(key) {
            if value.starts_with(':') {
                return Some(value.trim_start_matches(':').trim().trim_matches('"').trim_matches('\'').trim().to_string());
            }
        }
    }
    None
}

pub fn normalize_model(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    let without_provider = trimmed.split_once('/').map(|(_, model)| model).unwrap_or(trimmed);
    let without_level = without_provider.rsplit_once(':').map(|(model, _)| model).unwrap_or(without_provider);
    let model = without_level.trim();
    (!model.is_empty()).then(|| model.to_string())
}

pub fn profile_info(profile: &str, cwd: &Path) -> ProfileInfo {
    let text = resolve_profile(profile, cwd).unwrap_or_default();
    profile_info_from(&text)
}

pub fn profile_info_from(text: &str) -> ProfileInfo {
    ProfileInfo {
        description: frontmatter_field(text, "description").unwrap_or_default(),
        model: frontmatter_field(text, "models").and_then(|v| normalize_model(&v)),
        subagents: frontmatter_field(text, "subagents").map(|v| parse_list(&v)).unwrap_or_default(),
        skills: frontmatter_field(text, "skills").map(|v| parse_list(&v)).unwrap_or_default(),
    }
}

pub fn effective_model(profile: &str, cwd: &Path, override_model: Option<&str>, fallback: &str) -> String {
    if let Some(model) = override_model.map(str::trim).filter(|m| !m.is_empty()) {
        return model.to_string();
    }
    profile_info(profile, cwd).model.unwrap_or_else(|| fallback.to_string())
}

pub fn agent_model(agent: &crate::types::Agent, fallback: &str) -> String {
    effective_model(&agent.profile, Path::new(&agent.cwd), agent.model.as_deref(), fallback)
}

pub fn profile_summary(profile: &str, cwd: &Path) -> String {
    let info = profile_info(profile, cwd);
    let description: String = info.description.chars().take(120).collect();
    let source = resolve_profile_source(profile, cwd).unwrap_or_default();
    let mut names = vec![UNIVERSAL_SKILL.to_string()];
    for skill in info.skills {
        if !names.contains(&skill) {
            names.push(skill);
        }
    }
    let skills: Vec<String> = names.iter().map(|skill| match resolve_skill_source(skill) {
        Some(path) => format!("{} (source: {})", skill, path),
        None => skill.clone(),
    }).collect();
    format!("profile: {} (source: {}) — {} | skills: {} | available: {} | /profile <name>", profile, source,
        if description.is_empty() { "Ordo profile" } else { &description },
        if skills.is_empty() { "none".into() } else { skills.join(", ") },
        KNOWN_PROFILES.join(", "))
}

pub fn empty_state_skills(profile: &str, cwd: &Path) -> Vec<String> {
    profile_info(profile, cwd).skills
}

pub fn resolve_child_profile(
    parent_profile: &str,
    cwd: &Path,
    explicit: Option<&str>,
    name: &str,
) -> Result<String, String> {
    let parent = parent_profile.trim().to_ascii_lowercase();
    let target = match explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            if !is_known_profile(&lower) {
                return Err(format!("error: unknown profile {}", raw));
            }
            Some(lower)
        }
        None => infer_role(name).map(str::to_string),
    };
    let Some(target) = target else {
        return Ok(if parent.is_empty() { DEFAULT_PROFILE.into() } else { parent });
    };
    if !parent.is_empty() && parent != DEFAULT_PROFILE {
        let allowed = profile_info(&parent, cwd).subagents;
        if !allowed.is_empty() && !allowed.iter().any(|p| p == &target) {
            return Err(format!("error: profile {} cannot spawn {}", parent, target));
        }
    }
    Ok(target)
}
