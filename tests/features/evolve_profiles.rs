use crate::common;
use common::*;
use ordust::gui::model::{empty_state_rows, InputAction, SLASH_COMMANDS};
use ordust::profiles::{self, KNOWN_PROFILES};
use ordust::State;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn bundled_files() -> Vec<PathBuf> {
    let mut files = vec![root().join("assets/ordo/SKILL.md"), root().join("assets/ordo/AGENTS.md")];
    for profile in KNOWN_PROFILES {
        files.push(root().join(format!("assets/ordo/agents/{}.md", profile)));
    }
    files.push(root().join("assets/ordo/skills/ordust/SKILL.md"));
    files.push(root().join("assets/ordo/skills/ponytail/SKILL.md"));
    files
}

#[test]
fn bundled_ordo_assets_use_rust_cli_without_legacy_paths() {
    let files = bundled_files();
    assert_eq!(files.len(), 11);
    let universal = fs::read(root().join("assets/ordo/skills/ordust/SKILL.md")).unwrap();
    assert!(universal.len() <= 4096, "universal skill is {} bytes", universal.len());
    assert!(universal.starts_with(b"---\nname: ordust\n"));
    for path in &files {
        let text = fs::read_to_string(path).unwrap();
        for banned in ["orq.py", "Herdr", ".agents/skills/ordo-orchestration"] {
            assert!(!text.contains(banned), "{} mentions {}", path.display(), banned);
        }
        for banned in ["orq ", "watcher", "reviewpack", "python3"] {
            assert!(!text.contains(banned), "{} mentions {}", path.display(), banned);
        }
    }
    let skill = fs::read_to_string(root().join("assets/ordo/SKILL.md")).unwrap();
    for token in [
        "ordo agent <actor-ref> spawn", "ordo agent <actor-ref> message",
        "ordo agent <actor-ref> pause|resume", "ordo agent <actor-ref> retire",
        "ordo agent list", "ORDUST_ORDO_AGENT_BIN", "assets/ordo/",
        "ordust run --name", "<state_dir>/state.json",
    ] {
        assert!(skill.contains(token), "SKILL.md missing {}", token);
    }
    let agents = fs::read_to_string(root().join("assets/ordo/AGENTS.md")).unwrap();
    assert!(agents.contains("src/orchestration/"), "AGENTS.md missing Rust module layout");
    assert!(agents.contains("ORDUST_ORDO_AGENT_BIN"), "AGENTS.md missing spawn override");
    assert!(agents.contains("assets/ordo/"), "AGENTS.md missing bundled path");
    let worker = fs::read_to_string(root().join("assets/ordo/agents/worker.md")).unwrap();
    assert!(worker.contains("ordo agent <parent-ref> message") && !worker.contains("ordust ordo verify"));
}

#[test]
fn source_helpers_expose_bundled_and_override_paths() {
    let sb = sandbox("evolve-source-helpers");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/ordo-orchestration/agents")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/ordust")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/SKILL.md"), "IGNORED_CORE").unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/AGENTS.md"), "IGNORED_AGENTS").unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/agents/angel.md"), "IGNORED_ANGEL").unwrap();
    fs::write(home.join(".agents/skills/ordust/SKILL.md"), "IGNORED_UNIVERSAL").unwrap();
    let local = cwd.join(".ordust/agents/angel.md");
    fs::write(&local, "---\ndescription: Local\nskills: ponytail\n---\nLOCAL").unwrap();

    assert_eq!(profiles::ordo_core_source("SKILL.md").as_deref(), Some("assets/ordo/SKILL.md"));
    assert_eq!(profiles::ordo_core_source("AGENTS.md").as_deref(), Some("assets/ordo/AGENTS.md"));
    assert_eq!(profiles::ordo_core("SKILL.md").unwrap().contains("IGNORED_CORE"), false);
    assert_eq!(profiles::resolve_profile_source("angel", &cwd).as_deref(), Some(local.to_str().unwrap()));
    assert_eq!(profiles::resolve_profile_source("worker", &cwd).as_deref(),
        Some("assets/ordo/agents/worker.md"));
    assert_eq!(profiles::resolve_skill_source("ordo-orchestration"), None);
    assert_eq!(profiles::resolve_skill_source("ordust"), Some("assets/ordo/skills/ordust/SKILL.md".into()));
    assert_eq!(profiles::universal_skill_with_source().unwrap().1, "assets/ordo/skills/ordust/SKILL.md");
    let summary = profiles::profile_summary("angel", &cwd);
    assert!(summary.contains("ordust (source: assets/ordo/skills/ordust/SKILL.md)"), "{}", summary);
    assert!(summary.contains(&local.display().to_string()), "{}", summary);
    assert!(summary.contains("source:"), "{}", summary);
    assert!(summary.contains("/profile <name>"), "{}", summary);
}

#[test]
fn prompt_and_profile_status_report_source_paths() {
    let sb = sandbox("evolve-prompt-source");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/ordo-orchestration/agents")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/SKILL.md"), "IGNORED_CORE").unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/agents/angel.md"), "IGNORED_ANGEL").unwrap();
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run").arg("--name").arg("root")
        .current_dir(&cwd)
        .env("HOME", &home)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("OPENAI_BASE_URL", &server.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(status.status.success(), "stderr: {}", String::from_utf8_lossy(&status.stderr));
    let sys = server.stream_requests()[0]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys.contains("## Ordo skill\nsource: assets/ordo/SKILL.md"), "{}", &sys[..sys.len().min(300)]);
    assert!(sys.contains("## Ordo agents\nsource: assets/ordo/AGENTS.md"), "{}", &sys[..sys.len().min(300)]);
    assert!(sys.contains("## Skill: ordust\nsource: assets/ordo/skills/ordust/SKILL.md"), "{}", &sys[..sys.len().min(400)]);
    assert!(sys.contains("## Role profile: angel (source: assets/ordo/agents/angel.md)"), "{}", &sys[..sys.len().min(400)]);
    assert!(sys.contains("## Skill: ponytail\nsource: assets/ordo/skills/ponytail/SKILL.md"));
    assert!(!sys.contains("IGNORED_CORE") && !sys.contains("IGNORED_ANGEL") && !sys.contains("IGNORED_UNIVERSAL"));

    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].cwd = cwd.display().to_string();
    let mut view = ordust::gui::model::GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    view.input = "/profile".into();
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(ordust::gui::model::Action::Redraw)));
    assert!(view.status_line.contains("assets/ordo/agents/angel.md"), "{}", view.status_line);
    let ponytail_source = profiles::resolve_skill_source("ponytail").unwrap();
    assert!(view.status_line.contains(&format!("ponytail (source: {})", ponytail_source)), "{}", view.status_line);
    let slash = SLASH_COMMANDS.iter().find(|c| c.name == "/profile").unwrap();
    assert!(slash.description.contains("source"));
    let rows = empty_state_rows(&view);
    let skills = rows.iter().find(|(k, _)| k == "Skills").unwrap();
    assert!(skills.1.contains("ordo-orchestration (assets/ordo/SKILL.md)"), "{}", skills.1);
    assert!(skills.1.contains("ordust (assets/ordo/skills/ordust/SKILL.md)"), "{}", skills.1);
    assert!(skills.1.contains(&ponytail_source), "{}", skills.1);
    let _ = State::default();
}

#[test]
fn bundled_assets_are_loaded_verbatim_into_prompt() {
    let sb = sandbox("evolve-verbatim");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(&cwd).unwrap();
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run").arg("--name").arg("root")
        .current_dir(&cwd)
        .env("HOME", &sb.root)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("OPENAI_BASE_URL", &server.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(status.status.success(), "stderr: {}", String::from_utf8_lossy(&status.stderr));
    let reqs = server.stream_requests();
    let sys = reqs[0]["messages"][0]["content"].as_str().unwrap();
    let skill = fs::read_to_string(root().join("assets/ordo/SKILL.md")).unwrap();
    let agent = fs::read_to_string(root().join("assets/ordo/agents/angel.md")).unwrap();
    let universal = fs::read_to_string(root().join("assets/ordo/skills/ordust/SKILL.md")).unwrap();
    let ponytail = fs::read_to_string(root().join("assets/ordo/skills/ponytail/SKILL.md")).unwrap();
    assert!(sys.contains(&format!("## Skill: ordust\nsource: assets/ordo/skills/ordust/SKILL.md\n{}", universal.trim_end())),
        "bundled ordust SKILL.md not verbatim");
    assert!(sys.contains(&skill), "bundled SKILL.md not verbatim");
    assert!(sys.contains(&agent), "bundled angel.md not verbatim");
    assert!(sys.contains(&format!("## Skill: ponytail\nsource: assets/ordo/skills/ponytail/SKILL.md\n{}", ponytail.trim_end())),
        "bundled ponytail SKILL.md not verbatim");
}
