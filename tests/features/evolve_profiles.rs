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
    let mut files = vec![root().join("assets/ORCHESTRATION.md"), root().join("assets/ORDUST.md")];
    for profile in KNOWN_PROFILES {
        files.push(root().join(format!("assets/agents/{}.md", profile)));
    }
    files
}

#[test]
fn bundled_assets_use_rust_cli_without_legacy_paths() {
    let files = bundled_files();
    assert_eq!(files.len(), 9);
    let universal = fs::read(root().join("assets/ORDUST.md")).unwrap();
    assert!(universal.len() <= 4096, "universal skill is {} bytes", universal.len());
    assert!(universal.starts_with(b"---\nname: ordust\n"));
    for path in &files {
        let text = fs::read_to_string(path).unwrap();
        for banned in ["orq.py", "Herdr", ".agents/skills/ordo-orchestration", "ponytail", "Ordo core"] {
            assert!(!text.contains(banned), "{} mentions {}", path.display(), banned);
        }
        for banned in ["orq ", "watcher", "reviewpack", "python3"] {
            assert!(!text.contains(banned), "{} mentions {}", path.display(), banned);
        }
    }
    let skill = fs::read_to_string(root().join("assets/ORCHESTRATION.md")).unwrap();
    assert!(skill.len() <= 4096, "ORCHESTRATION.md is {} bytes", skill.len());
    for token in [
        "ordo agent <actor-ref> spawn", "ordo agent <actor-ref> message",
        "ordo agent <actor-ref> pause|resume", "ordo agent <actor-ref> retire",
        "ordo agent list", "agents/<role>.md",
        "<state_dir>/state.json",
    ] {
        assert!(skill.contains(token), "ORCHESTRATION.md missing {}", token);
    }
    let worker = fs::read_to_string(root().join("assets/agents/worker.md")).unwrap();
    assert!(worker.contains("ordo agent <parent-ref> message") && !worker.contains("ordust ordo verify"));
}

#[test]
fn source_helpers_expose_bundled_and_override_paths() {
    let sb = sandbox("evolve-source-helpers");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/orchestration/agents")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/ordust")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/orchestration/SKILL.md"), "IGNORED_ORCHESTRATION").unwrap();
    fs::write(home.join(".agents/skills/orchestration/agents/angel.md"), "IGNORED_ANGEL").unwrap();
    fs::write(home.join(".agents/skills/ordust/SKILL.md"), "IGNORED_UNIVERSAL").unwrap();
    let local = cwd.join(".ordust/agents/angel.md");
    fs::write(&local, "---\ndescription: Local\n---\nLOCAL").unwrap();

    assert_eq!(profiles::orchestration_source().as_deref(), Some("assets/ORCHESTRATION.md"));
    assert!(!profiles::orchestration_with_source().unwrap().0.contains("IGNORED_ORCHESTRATION"));
    assert_eq!(profiles::resolve_profile_source("angel", &cwd).as_deref(), Some(local.to_str().unwrap()));
    assert_eq!(profiles::resolve_profile_source("worker", &cwd).as_deref(),
        Some("assets/agents/worker.md"));
    assert_eq!(profiles::resolve_skill_source("orchestration").as_deref(), Some("assets/ORCHESTRATION.md"));
    assert_eq!(profiles::resolve_skill_source("ordust").as_deref(), Some("assets/ORDUST.md"));
    assert_eq!(profiles::universal_skill_with_source().unwrap().1, "assets/ORDUST.md");
    let summary = profiles::profile_summary("angel", &cwd);
    assert!(summary.contains("ordust (source: assets/ORDUST.md)"), "{}", summary);
    assert!(summary.contains(&local.display().to_string()), "{}", summary);
    assert!(summary.contains("source:"), "{}", summary);
    assert!(summary.contains("/profile <name>"), "{}", summary);
}

#[test]
fn prompt_and_profile_status_report_source_paths() {
    let sb = sandbox("evolve-prompt-source");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/orchestration/agents")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/orchestration/SKILL.md"), "IGNORED_ORCHESTRATION").unwrap();
    fs::write(home.join(".agents/skills/orchestration/agents/angel.md"), "IGNORED_ANGEL").unwrap();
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
    assert!(sys.contains("## Orchestration\nsource: assets/ORCHESTRATION.md"), "{}", &sys[..sys.len().min(300)]);
    assert!(sys.contains("## Skill: ordust\nsource: assets/ORDUST.md"), "{}", &sys[..sys.len().min(400)]);
    assert!(sys.contains("## Role profile: angel (source: assets/agents/angel.md)"), "{}", &sys[..sys.len().min(400)]);
    assert!(!sys.contains("IGNORED_ORCHESTRATION") && !sys.contains("IGNORED_ANGEL") && !sys.contains("IGNORED_UNIVERSAL"));

    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].cwd = cwd.display().to_string();
    let mut view = ordust::gui::model::GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    view.input = "/profile".into();
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(ordust::gui::model::Action::Redraw)));
    assert!(view.status_line.contains("assets/agents/angel.md"), "{}", view.status_line);
    assert!(view.status_line.contains("ordust (source: assets/ORDUST.md)"), "{}", view.status_line);
    let slash = SLASH_COMMANDS.iter().find(|c| c.name == "/profile").unwrap();
    assert!(slash.description.contains("source"));
    let rows = empty_state_rows(&view);
    let skills = rows.iter().find(|(k, _)| k == "Skills").unwrap();
    assert!(skills.1.contains("orchestration (assets/ORCHESTRATION.md)"), "{}", skills.1);
    assert!(skills.1.contains("ordust (assets/ORDUST.md)"), "{}", skills.1);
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
    let orchestration = fs::read_to_string(root().join("assets/ORCHESTRATION.md")).unwrap();
    let agent = fs::read_to_string(root().join("assets/agents/angel.md")).unwrap();
    let universal = fs::read_to_string(root().join("assets/ORDUST.md")).unwrap();
    assert!(sys.contains(&format!("## Orchestration\nsource: assets/ORCHESTRATION.md\n{}", orchestration.trim_end())),
        "bundled ORCHESTRATION.md not verbatim");
    assert!(sys.contains(&format!("## Skill: ordust\nsource: assets/ORDUST.md\n{}", universal.trim_end())),
        "bundled ORDUST.md not verbatim");
    assert!(sys.contains(&format!("## Role profile: angel (source: assets/agents/angel.md)\n{}", agent.trim_end())),
        "bundled angel.md not verbatim");
}
