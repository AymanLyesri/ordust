use super::GuiState;
use crate::profiles::{empty_state_skills, ordo_core_source, profile_info, resolve_profile_source, resolve_skill_source, DEFAULT_PROFILE, UNIVERSAL_SKILL};
use std::path::Path;

pub fn empty_state_rows(view: &GuiState) -> Vec<(String, String)> {
    let agent = view.selected_agent();
    let profile = agent
        .map(|a| a.profile.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(DEFAULT_PROFILE);
    let selected_ws = view.selected_workspace();
    let workspace = match agent {
        Some(a) => view.state.workspaces.iter().find(|w| w.id == a.workspace),
        None => selected_ws.as_deref().and_then(|id| view.state.workspaces.iter().find(|w| w.id == id)),
    };
    let cwd = agent
        .map(|a| a.cwd.as_str())
        .or_else(|| workspace.map(|w| w.path.as_str()))
        .unwrap_or("");
    let path = Path::new(cwd);
    let info = profile_info(profile, path);
    let description = if info.description.trim().is_empty() {
        "Ordo profile".to_string()
    } else {
        super::shorten(&info.description.replace(['\r', '\n'], " "), 120)
    };
    let mut skills = vec!["ordo-orchestration".to_string(), UNIVERSAL_SKILL.to_string()];
    for skill in empty_state_skills(profile, path) {
        if !skills.contains(&skill) {
            skills.push(skill);
        }
    }
    let skills_value = skills.iter().map(|skill| {
        let source = if skill == "ordo-orchestration" {
            ordo_core_source("SKILL.md")
        } else {
            resolve_skill_source(skill)
        };
        match source {
            Some(path) => format!("{} ({})", skill, path),
            None => skill.clone(),
        }
    }).collect::<Vec<_>>().join(", ");
    let profile_value = match resolve_profile_source(profile, path) {
        Some(source) => format!("{} — {} ({})", profile, description, source),
        None => format!("{} — {}", profile, description),
    };
    let workspace_value = match workspace {
        Some(w) if cwd.is_empty() || cwd == w.path => format!("{} · {}", w.name, w.path),
        Some(w) => format!("{} · {} ({})", w.name, cwd, w.path),
        None if !cwd.is_empty() => cwd.to_string(),
        None => "none — press w or + to add a workspace".to_string(),
    };
    let permission = match view.permission_mode.as_str() {
        "yolo" => "yolo — allow all tools",
        "auto" => "auto — cwd write fence",
        "strict" => "strict — read-only without approval",
        other => other,
    };
    vec![
        ("Profile".into(), profile_value),
        ("Skills".into(), skills_value),
        ("Model".into(), view.effective_model().to_string()),
        ("Provider".into(), view.effective_provider().to_string()),
        ("Context".into(), format!("{} tokens", view.context_cap)),
        ("Workspace".into(), workspace_value),
        ("Permission".into(), permission.to_string()),
    ]
}

pub fn empty_state_hints() -> Vec<(&'static str, &'static str)> {
    vec![
        ("/profile", "show or switch profile"),
        ("Ctrl+K", "command palette"),
        ("?", "keyboard shortcuts"),
        ("right-click", "copy or revert"),
        ("Enter", "send a prompt"),
    ]
}
