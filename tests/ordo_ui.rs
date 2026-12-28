use crate::common;
use common::*;
use ordust::gui::model::{empty_state_hints, empty_state_rows, GuiState, TranscriptLine, TranscriptKind};
use ordust::State;
use std::fs;

fn row<'a>(rows: &'a [(String, String)], key: &str) -> &'a str {
    rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn view_for(sb: &Sandbox, state: State, cap: usize) -> GuiState {
    GuiState::with_model(state, &sb.state, "fake-model", cap)
}

#[test]
fn empty_state_rows_show_profile_skills_and_runtime() {
    let sb = sandbox("ordo-ui-profile");
    let agents = sb.root.join(".ordust/agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(agents.join("angel.md"),
        "---\ndescription: Local scratch companion\nskills: local-skill, ponytail\n---\n# Angel\n").unwrap();
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].profile = "angel".into();
    let view = view_for(&sb, state, 128_000);
    let rows = empty_state_rows(&view);
    assert_eq!(row(&rows, "Profile"),
        format!("angel — Local scratch companion ({})", agents.join("angel.md").display()));
    assert_eq!(row(&rows, "Skills"), format!("ordo-orchestration (assets/ordo/SKILL.md), ordust (assets/ordo/skills/ordust/SKILL.md), local-skill, ponytail ({})",
        ordust::profiles::resolve_skill_source("ponytail").unwrap()));
    assert_eq!(row(&rows, "Model"), "fake-model");
    assert_eq!(row(&rows, "Context"), "128000 tokens");
    assert!(row(&rows, "Workspace").contains("proj"));
    assert!(row(&rows, "Workspace").contains(&sb.root.display().to_string()));
    assert!(row(&rows, "Permission").starts_with("yolo"));
    assert!(rows.iter().all(|(_, v)| !v.is_empty()));
}

#[test]
fn empty_state_rows_fall_back_when_no_agent_or_workspace() {
    let sb = sandbox("ordo-ui-empty");
    let view = view_for(&sb, State::default(), 1_000_000);
    let rows = empty_state_rows(&view);
    assert!(row(&rows, "Profile").starts_with("angel — "));
    assert!(row(&rows, "Profile").contains("assets/ordo/agents/angel.md"));
    assert!(row(&rows, "Skills").contains("ordo-orchestration (assets/ordo/SKILL.md)"));
    assert!(row(&rows, "Skills").contains("ordust (assets/ordo/skills/ordust/SKILL.md)"));
    assert!(row(&rows, "Skills").contains(&format!("ponytail ({})",
        ordust::profiles::resolve_skill_source("ponytail").unwrap())));
    assert_eq!(row(&rows, "Model"), "fake-model");
    assert!(!row(&rows, "Provider").is_empty());
    assert_eq!(row(&rows, "Context"), "1000000 tokens");
    assert!(row(&rows, "Workspace").contains("press w or +"));
    assert!(row(&rows, "Permission").starts_with("yolo"));
}

#[test]
fn empty_state_rows_follow_agent_overrides_and_permission() {
    let sb = sandbox("ordo-ui-overrides");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].profile = "worker".into();
    state.agents[0].model = Some("override-model".into());
    let mut view = view_for(&sb, state, 64_000);
    view.provider = "custom".into();
    view.permission_mode = "strict".into();
    let rows = empty_state_rows(&view);
    assert!(row(&rows, "Profile").starts_with("worker — "));
    assert!(row(&rows, "Profile").contains("assets/ordo/agents/worker.md"));
    assert!(row(&rows, "Skills").contains("ordo-orchestration (assets/ordo/SKILL.md)"));
    assert!(row(&rows, "Skills").contains("ordust (assets/ordo/skills/ordust/SKILL.md)"));
    assert!(row(&rows, "Skills").contains(&format!("ponytail ({})",
        ordust::profiles::resolve_skill_source("ponytail").unwrap())));
    assert_eq!(row(&rows, "Model"), "override-model");
    assert_eq!(row(&rows, "Provider"), "custom");
    assert_eq!(row(&rows, "Context"), "64000 tokens");
    assert!(row(&rows, "Permission").starts_with("strict"));
    view.permission_mode = "auto".into();
    assert!(row(&empty_state_rows(&view), "Permission").starts_with("auto"));
}

#[test]
fn empty_state_hints_cover_core_shortcuts_concisely() {
    let hints = empty_state_hints();
    let keys: Vec<&str> = hints.iter().map(|(k, _)| *k).collect();
    for expected in ["/profile", "Ctrl+K", "?", "right-click", "Enter"] {
        assert!(keys.contains(&expected), "missing hint {}", expected);
    }
    assert_eq!(keys.len(), hints.len());
    for key in &keys {
        assert_eq!(keys.iter().filter(|k| *k == key).count(), 1);
    }
    assert!(hints.iter().all(|(k, l)| !k.is_empty() && !l.is_empty() && l.len() <= 32));
}

#[test]
fn empty_state_helper_is_pure_and_leaves_transcripts_untouched() {
    let sb = sandbox("ordo-ui-pure");
    let state = state_with(&sb.root, &sb.state);
    let id = state.agents[0].id.clone();
    let mut view = view_for(&sb, state, 60_000);
    let before = empty_state_rows(&view);
    assert!(view.transcript_lines().is_empty());
    view.transcripts.insert(id.clone(), vec![TranscriptLine {
        kind: TranscriptKind::User,
        text: "hello".into(),
    }]);
    assert_eq!(empty_state_rows(&view), before);
    assert_eq!(view.transcript_lines().len(), 1);
    assert_eq!(view.transcript_lines()[0].text, "hello");
}
