use crate::common;
use common::*;
use ordust::gui::model::{status_bar_text, Action, GuiState, InputAction, KeyInput, TreeRow};
use ordust::profiles::{self, KNOWN_PROFILES};
use ordust::{Engine, State};
use serde_json::json;
use std::fs;
use std::path::Path;

fn key(c: &str) -> KeyInput {
    KeyInput { key: c.into(), control: false, alt: false, shift: false }
}

fn view(sb: &Sandbox) -> GuiState {
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "idle".into();
    GuiState::with_model(state, &sb.state, "fake-model", 60_000)
}

#[test]
fn bundled_system_asset_is_embedded_injected_first_and_has_no_override_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let asset = fs::read_to_string(root.join("assets/SYSTEM.md")).unwrap();
    assert_eq!(asset, profiles::SYSTEM_ASSET);
    assert!(asset.starts_with("## Environment\n"));
    assert!(asset.contains("{{CWD}}"));
    assert!(asset.contains("do NOT prefix commands with `cd <dir> &&`"));
    assert!(asset.contains("## Tool use policy"));
    for needle in ["tool loop detected", "50 KiB", "2000 lines", "60 s", "600 s", "1000 turns", "5 MB", "image <mime> WxH <path> (attached)", "a summary is not proof", "dd of=", "truncate", "perl -i", "ruby -i"] {
        assert!(profiles::system_asset_with_cwd(Path::new("/tmp/x")).0.contains(needle), "SYSTEM.md missing {}", needle);
    }
    assert_eq!(profiles::system_asset_with_cwd(Path::new("/tmp/x")).1, "assets/SYSTEM.md");

    let sb = sandbox("system-asset");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(cwd.join(".ordust")).unwrap();
    fs::write(cwd.join("SYSTEM.md"), "OVERRIDE_SYSTEM").unwrap();
    fs::write(cwd.join(".ordust/SYSTEM.md"), "LOCAL_OVERRIDE_SYSTEM").unwrap();
    let home = sb.root.join("home");
    fs::create_dir_all(home.join(".config/ordust")).unwrap();
    fs::write(home.join(".config/ordust/SYSTEM.md"), "HOME_OVERRIDE_SYSTEM").unwrap();
    assert!(!std::path::Path::new("SYSTEM.md").exists(), "runtime cwd must not contain SYSTEM.md");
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
    assert!(sys.starts_with(&format!("## Environment\nWorking directory: {}\n", cwd.display())), "{}", &sys[..sys.len().min(300)]);
    assert!(sys.contains("source: assets/SYSTEM.md"));
    assert!(!sys.contains("{{CWD}}"));
    assert!(sys.contains("do NOT prefix commands with `cd <dir> &&`"));
    assert!(sys.contains("## Tool use policy"));
    assert!(sys.contains(&format!("Working directory: {}", cwd.display())));
    assert!(!sys.contains("OVERRIDE_SYSTEM") && !sys.contains("LOCAL_OVERRIDE_SYSTEM") && !sys.contains("HOME_OVERRIDE_SYSTEM"));
    assert!(sys.find("## Environment").unwrap() < sys.find("## Tool use policy").unwrap());
    assert!(sys.find("## Tool use policy").unwrap() < sys.find("## Ordo skill").unwrap());
}

#[test]
fn bundled_ordo_assets_exist_and_are_wired() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let core = fs::read_to_string(root.join("assets/ordo/SKILL.md")).unwrap();
    let agents_md = fs::read_to_string(root.join("assets/ordo/AGENTS.md")).unwrap();
    assert!(core.starts_with("---\nname: ordo-orchestration"));
    assert!(core.contains("## Shared role rules"));
    assert!(agents_md.contains("Ordo is a role-based orchestration layer"));
    for profile in KNOWN_PROFILES {
        let text = fs::read_to_string(root.join(format!("assets/ordo/agents/{}.md", profile))).unwrap();
        assert!(text.contains("description:"), "missing description in {}", profile);
    }
    let universal = fs::read_to_string(root.join("assets/ordo/skills/ordust/SKILL.md")).unwrap();
    assert!(universal.starts_with("---\nname: ordust\n"));
    assert!(universal.len() <= 4096);
    assert!(universal.contains("ordust run") && universal.contains("control.sock"));
    let ponytail = fs::read_to_string(root.join("assets/ordo/skills/ponytail/SKILL.md")).unwrap();
    assert!(ponytail.contains("# Ponytail"));
    assert_eq!(KNOWN_PROFILES.len(), 7);
    assert!(KNOWN_PROFILES.contains(&"researcher"));
    assert_eq!(profiles::DEFAULT_PROFILE, "angel");
}

#[test]
fn home_agents_ordo_orchestration_is_ignored_and_local_overrides_win() {
    let sb = sandbox("ordo-override");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/ordo-orchestration/agents")).unwrap();
    fs::create_dir_all(home.join(".agents/skills/ponytail")).unwrap();
    fs::create_dir_all(home.join(".config/ordust/agents")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/SKILL.md"), "OVERRIDE_CORE").unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/AGENTS.md"), "OVERRIDE_AGENTS").unwrap();
    fs::write(home.join(".agents/skills/ordo-orchestration/agents/angel.md"), "HOME_ORDO_PROFILE_MARKER").unwrap();
    fs::write(home.join(".agents/skills/ponytail/SKILL.md"), "OVERRIDE_SKILL").unwrap();
    fs::write(home.join(".config/ordust/agents/angel.md"), "CONFIG_AGENT").unwrap();
    fs::write(cwd.join(".ordust/agents/angel.md"), "LOCAL_AGENT").unwrap();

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
    assert!(sys.contains("## Ordo skill\nsource: assets/ordo/SKILL.md"), "{}", sys);
    assert!(sys.contains("## Ordo agents\nsource: assets/ordo/AGENTS.md"), "{}", sys);
    assert!(!sys.contains("OVERRIDE_CORE") && !sys.contains("OVERRIDE_AGENTS"), "{}", sys);
    assert!(sys.contains(&format!("## Role profile: angel (source: {})\nLOCAL_AGENT",
        cwd.join(".ordust/agents/angel.md").display())), "{}", sys);
    assert!(!sys.contains("CONFIG_AGENT") && !sys.contains("HOME_ORDO_PROFILE_MARKER"), "{}", sys);
    assert!(!sys.contains("## Skill: ponytail"), "{}", sys);

    fs::remove_file(cwd.join(".ordust/agents/angel.md")).unwrap();
    let server2 = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let status2 = std::process::Command::new(env!("CARGO_BIN_EXE_ordust"))
        .arg("run").arg("--name").arg("root")
        .current_dir(&cwd)
        .env("HOME", &home)
        .env("ORDUST_CONFIG", sb.root.join("no-config.json"))
        .env("ORDUST_STATE_DIR", &sb.state)
        .env("OPENAI_BASE_URL", &server2.url)
        .env("OPENAI_API_KEY", "test-key")
        .env("ORDUST_MODEL", "fake-model")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(status2.status.success(), "stderr: {}", String::from_utf8_lossy(&status2.stderr));
    let sys2 = server2.stream_requests()[0]["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sys2.contains(&format!("## Role profile: angel (source: {})\nCONFIG_AGENT",
        home.join(".config/ordust/agents/angel.md").display())), "{}", sys2);
    assert!(sys2.contains("source: assets/ordo/SKILL.md") && sys2.contains("source: assets/ordo/AGENTS.md"), "{}", sys2);
    assert!(!sys2.contains("HOME_ORDO_PROFILE_MARKER"), "{}", sys2);
}

#[test]
fn default_angel_profile_survives_old_state_and_engine_updates() {
    let sb = sandbox("ordo-default");
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (engine, _rx) = Engine::new(config(&server.url, 60_000), State::default(), sb.state.clone());
    let mut a = common::agent("a1", "root", &sb.root, &sb.state);
    a.status = "idle".into();
    {
        let mut state = engine.rt.state.lock().unwrap();
        state.agents.push(a);
        save_state(&sb.state, &state).unwrap();
    }
    let raw = fs::read_to_string(sb.state.join("state.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    json["agents"][0].as_object_mut().unwrap().remove("profile");
    fs::write(sb.state.join("state.json"), serde_json::to_string(&json).unwrap()).unwrap();
    let loaded = load_state(&sb.state).unwrap();
    assert_eq!(loaded.agents[0].profile, "angel");

    assert!(engine.set_profile("a1", "worker").is_ok());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].profile, "worker");
    assert!(engine.set_profile("a1", "wizard").is_err());
    assert_eq!(load_state(&sb.state).unwrap().agents[0].profile, "worker");
    drop(server);
}

#[test]
fn profile_slash_status_set_and_unknown() {
    let sb = sandbox("ordo-slash");
    let mut view = view(&sb);
    view.input = "/profile".into();
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::Redraw)));
    assert!(view.status_line.contains("profile: angel (source: assets/ordo/agents/angel.md)"), "{}", view.status_line);
    assert!(view.status_line.contains("skills: ordust (source: assets/ordo/skills/ordust/SKILL.md)"), "{}", view.status_line);
    assert!(view.status_line.contains(&format!("ponytail (source: {})",
        profiles::resolve_skill_source("ponytail").unwrap())), "{}", view.status_line);
    assert!(view.status_line.contains("foreman") && view.status_line.contains("researcher"), "{}", view.status_line);
    assert!(view.status_line.contains("/profile <name>"), "{}", view.status_line);
    assert_eq!(view.input, "");

    view.input = "/profile worker".into();
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::SetProfile {
        agent_id: "a1".into(), profile: "worker".into(),
    })));
    view.input = "/help".into();
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::Redraw)));
    assert!(view.status_line.contains("/profile"), "{}", view.status_line);
    view.input = "/".into();
    assert_eq!(view.handle_key(key("/")), Action::Redraw);
    assert!(view.slash_items().iter().any(|c| c.name == "/profile"));
}

#[test]
fn spawn_child_profile_explicit_inferred_inherit_and_allowlist() {
    let sb = sandbox("ordo-spawn");
    let cwd = sb.root.as_path();
    assert_eq!(profiles::resolve_child_profile("angel", cwd, None, "generic").unwrap(), "angel");
    assert_eq!(profiles::resolve_child_profile("angel", cwd, None, "worker-task").unwrap(), "worker");
    assert_eq!(profiles::resolve_child_profile("angel", cwd, None, "researcher-task").unwrap(), "researcher");
    assert_eq!(profiles::resolve_child_profile("angel", cwd, Some("foreman"), "generic").unwrap(), "foreman");
    assert_eq!(profiles::resolve_child_profile("angel", cwd, Some("scout"), "generic").unwrap(), "scout");
    assert!(profiles::resolve_child_profile("angel", cwd, Some("wizard"), "generic").is_err());
    assert!(profiles::resolve_child_profile("planner", cwd, Some("worker"), "generic").is_err());
    assert_eq!(profiles::resolve_child_profile("planner", cwd, Some("scout"), "generic").unwrap(), "scout");
    assert_eq!(profiles::resolve_child_profile("planner", cwd, None, "generic").unwrap(), "planner");
    assert_eq!(profiles::resolve_child_profile("worker", cwd, None, "scout-x").unwrap(), "scout");
    assert_eq!(profiles::resolve_child_profile("Angel", cwd, None, "generic").unwrap(), "angel");
    assert_eq!(profiles::resolve_child_profile("  ANGEL  ", cwd, Some("Foreman"), "generic").unwrap(), "foreman");
    assert_eq!(profiles::resolve_child_profile("Planner", cwd, None, "generic").unwrap(), "planner");
    assert_eq!(profiles::resolve_child_profile("Planner", cwd, Some("Scout"), "generic").unwrap(), "scout");
    assert!(profiles::resolve_child_profile("Planner", cwd, Some("Worker"), "generic").is_err());
    assert_eq!(profiles::resolve_child_profile("Worker", cwd, None, "Scout-X").unwrap(), "scout");

    let calls = vec![tool_frame(0, Some("c1"), Some("spawn_agent"),
        Some(&json!({"prompt": "do work", "name": "foreman-job", "role": "foreman"}).to_string()), Some("tool_calls"))];
    let server = FakeServer::start(vec![
        Reply::sse(&calls),
        Reply::sse(&[text_frame("done", Some("stop"))]),
        Reply::sse(&[text_frame("child ok", Some("stop"))]),
    ]);
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "working".into();
    let rt = runtime(&server.url, state, &sb.state, 60_000);
    let mut sink = VecSink(Vec::new());
    let root = rt.state.lock().unwrap().agents[0].clone();
    let _ = run_agent_turn(&rt, &root, "go", &mut sink);
    let saved = load_state(&sb.state).unwrap();
    let child = saved.agents.iter().find(|a| a.parent_id.is_some()).expect("child not created");
    assert_eq!(child.profile, "foreman");
    let reqs = server.stream_requests();
    assert!(reqs.iter().any(|r| r["messages"][0]["content"].as_str().unwrap_or("")
        .contains("## Role profile: foreman")), "{:?}", reqs.len());
    drop(server);
}

#[test]
fn engine_spawn_child_sets_profile_and_tool_rejects_invalid_role() {
    let sb = sandbox("ordo-engine-spawn");
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let (engine, _rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    let child = engine.spawn_child("a1", "researcher-task", None).unwrap();
    assert_eq!(child.profile, "researcher");
    assert_eq!(load_state(&sb.state).unwrap().agents.iter().find(|a| a.id == child.id).unwrap().profile, "researcher");
    let generic = engine.spawn_child("a1", "helper", None).unwrap();
    assert_eq!(generic.profile, "angel");
    drop(server);

    let calls = vec![tool_frame(0, Some("c1"), Some("spawn_agent"),
        Some(&json!({"prompt": "go", "role": "wizard"}).to_string()), Some("tool_calls"))];
    let server2 = FakeServer::start(vec![
        Reply::sse(&calls),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "working".into();
    let rt2 = runtime(&server2.url, state, &sb.state, 60_000);
    let mut sink = VecSink(Vec::new());
    let root2 = rt2.state.lock().unwrap().agents[0].clone();
    let _ = run_agent_turn(&rt2, &root2, "go", &mut sink);
    let results: Vec<String> = server2.stream_requests()[1]["messages"].as_array().unwrap().iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(results.iter().any(|r| r.contains("unknown profile wizard")), "{:?}", results);
    drop(server2);
}

#[test]
fn prompt_sections_include_profile_skills_and_respect_cap() {
    let sb = sandbox("ordo-prompt");
    let home = sb.root.join("home");
    let cwd = sb.root.join("proj");
    fs::create_dir_all(home.join(".agents/skills/ordo-orchestration/agents")).unwrap();
    fs::create_dir_all(cwd.join(".ordust/agents")).unwrap();
    let long = format!("PROFILE_HEAD{}PROFILE_TAIL", "p".repeat(20_000));
    fs::write(cwd.join(".ordust/agents/angel.md"), format!("---\ndescription: Custom\nskills: ponytail,unknown-skill\n---\n{}", long)).unwrap();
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
    let pos = |s: &str| sys.find(s).unwrap_or_else(|| panic!("missing {}", s));
    assert!(pos("## Ordo skill") < pos("## Ordo agents"));
    assert!(pos("## Ordo agents") < pos("## Skill: ordust"));
    assert!(pos("## Skill: ordust") < pos("## Role profile: angel"));
    assert!(pos("## Role profile: angel") < pos("## Skill: ponytail"));
    assert!(sys.contains("PROFILE_HEAD") && !sys.contains("PROFILE_TAIL"));
    assert!(!sys.contains("## Skill: unknown-skill"));
    let section = sys.split("## Role profile: angel").nth(1).unwrap().split("## Skill: ponytail").next().unwrap();
    assert!(section.trim().len() <= 16 * 1024, "{}", section.len());
}

#[test]
fn status_bar_shows_profile_and_tree_ranks_researcher() {
    let sb = sandbox("ordo-status-tree");
    let mut state = state_with(&sb.root, &sb.state);
    state.agents[0].status = "idle".into();
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);
    assert!(status_bar_text(&view).contains("| angel |"), "{}", status_bar_text(&view));
    view.state.agents[0].profile = "foreman".into();
    view.rebuild_rows();
    assert!(status_bar_text(&view).contains("| foreman |"), "{}", status_bar_text(&view));

    let sb2 = sandbox("ordo-tree-rank");
    let mut state = State {
        ui: Default::default(),
        workspaces: vec![ordust::Workspace {
            id: "w1".into(), name: "proj".into(), path: sb2.root.display().to_string(),
            system_prompt: None, acceptance_cmd: None, verify: None,
        }],
        agents: Vec::new(),
    };
    for (i, role) in ["scout", "reviewer", "worker", "researcher", "planner", "foreman"].iter().enumerate() {
        let mut a = common::agent(&format!("a{}", i), &format!("{}-job", role), &sb2.root, &sb2.state);
        a.created = i as u64 + 1;
        state.agents.push(a);
    }
    let view2 = GuiState::with_model(state, &sb2.state, "fake-model", 60_000);
    let names: Vec<&str> = view2.rows.iter().filter_map(|r| match r {
        TreeRow::Agent { agent, .. } => Some(agent.name.as_str()),
        _ => None,
    }).collect();
    assert_eq!(names, vec!["foreman-job", "planner-job", "researcher-job", "worker-job", "reviewer-job", "scout-job"]);
}

#[test]
fn empty_state_skills_helper_reports_profile_skills() {
    let sb = sandbox("ordo-empty-skills");
    assert_eq!(profiles::empty_state_skills("angel", &sb.root), vec!["ponytail".to_string()]);
    assert_eq!(profiles::empty_state_skills("scout", &sb.root), vec!["ponytail".to_string()]);
    assert_eq!(profiles::profile_info("angel", &sb.root).subagents,
        vec!["foreman", "researcher", "scout", "worker"]);
    assert!(!profiles::profile_info("angel", &sb.root).description.is_empty());
}

#[test]
fn frontmatter_models_normalize_provider_prefix_and_level() {
    assert_eq!(profiles::normalize_model("opencode-go/deepseek-v4.1-flash"), Some("deepseek-v4.1-flash".into()));
    assert_eq!(profiles::normalize_model(" opencode-go/hy4-flash:high "), Some("hy4-flash".into()));
    assert_eq!(profiles::normalize_model("opencode-go/beam-contributor:max"), Some("beam-contributor".into()));
    assert_eq!(profiles::normalize_model("Mixed-Case/My-Model:low"), Some("My-Model".into()));
    assert_eq!(profiles::normalize_model(""), None);
    assert_eq!(profiles::normalize_model("provider/"), None);
    let info = profiles::profile_info_from("---\ndescription: Test\nmodels: opencode-go/hy4-flash:low\n---\nbody");
    assert_eq!(info.model.as_deref(), Some("hy4-flash"));
    assert_eq!(info.description, "Test");
}

#[test]
fn profile_models_drive_effective_model_and_overrides() {
    let sb = sandbox("ordo-models");
    assert_eq!(profiles::profile_info("angel", &sb.root).model.as_deref(), Some("deepseek-v4.1-flash"));
    assert_eq!(profiles::profile_info("worker", &sb.root).model.as_deref(), Some("hy4-flash"));
    assert_eq!(profiles::profile_info("researcher", &sb.root).model.as_deref(), Some("hy4-flash"));
    assert_eq!(profiles::profile_info("scout", &sb.root).model.as_deref(), Some("beam-contributor"));
    assert_eq!(profiles::effective_model("angel", &sb.root, None, "fake-model"), "deepseek-v4.1-flash");
    assert_eq!(profiles::effective_model("angel", &sb.root, Some("custom-model"), "fake-model"), "custom-model");
    let mut state = state_with(&sb.root, &sb.state);
    assert_eq!(profiles::agent_model(&state.agents[0], "fake-model"), "deepseek-v4.1-flash");
    state.agents[0].model = Some("custom-model".into());
    assert_eq!(profiles::agent_model(&state.agents[0], "fake-model"), "custom-model");
    state.agents[0].model = None;
    state.agents[0].profile = "worker".into();
    assert_eq!(profiles::agent_model(&state.agents[0], "fake-model"), "hy4-flash");
    fs::create_dir_all(sb.root.join(".ordust/agents")).unwrap();
    fs::write(sb.root.join(".ordust/agents/angel.md"),
        "---\ndescription: Local\nmodels: provider/Custom-Model:max\n---\nbody").unwrap();
    assert_eq!(profiles::effective_model("angel", &sb.root, None, "fake-model"), "Custom-Model");
}

fn wait_idle(engine: &Engine, id: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while engine.is_active(id) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!engine.is_active(id), "agent {} did not finish", id);
}

#[test]
fn spawned_child_uses_its_profile_model() {
    let sb = sandbox("ordo-child-model");
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("PARENT", Some("stop"))]),
        Reply::sse(&[text_frame("CHILD", Some("stop"))]),
    ]);
    let (engine, _rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "parent go").unwrap());
    wait_idle(&engine, "a1");
    let child = engine.spawn_child("a1", "worker-job", Some("child go")).unwrap();
    assert_eq!(child.profile, "worker");
    assert_eq!(child.model, None);
    wait_idle(&engine, &child.id);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0]["model"], "deepseek-v4.1-flash");
    assert_eq!(reqs[1]["model"], "hy4-flash");
}

#[test]
fn model_override_and_profile_switch_update_requests_and_status() {
    let sb = sandbox("ordo-model-switch");
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("ONE", Some("stop"))]),
        Reply::sse(&[text_frame("TWO", Some("stop"))]),
        Reply::sse(&[text_frame("THREE", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 60_000), state_with(&sb.root, &sb.state), sb.state.clone());
    let mut view = view(&sb);
    assert_eq!(engine.set_model("a1", Some("special-model")).unwrap(), "special-model");
    view.refresh_state(engine.rt.state.lock().unwrap().clone());
    assert!(status_bar_text(&view).contains("special-model"));
    view.set_input("/model default".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Slash(Action::SetModel { agent_id: "a1".into(), model: None })));
    assert_eq!(engine.set_model("a1", None).unwrap(), "deepseek-v4.1-flash");
    view.refresh_state(engine.rt.state.lock().unwrap().clone());
    assert!(status_bar_text(&view).contains("deepseek-v4.1-flash"));
    engine.set_profile("a1", "worker").unwrap();
    view.refresh_state(engine.rt.state.lock().unwrap().clone());
    assert!(status_bar_text(&view).contains("hy4-flash"), "{}", status_bar_text(&view));
    assert_eq!(engine.set_model("a1", Some("pinned-model")).unwrap(), "pinned-model");
    engine.set_profile("a1", "scout").unwrap();
    assert_eq!(engine.set_model("a1", None).unwrap(), "beam-contributor");
    view.refresh_state(engine.rt.state.lock().unwrap().clone());
    assert!(status_bar_text(&view).contains("beam-contributor"), "{}", status_bar_text(&view));

    engine.set_model("a1", Some("special-model")).unwrap();
    engine.submit("a1", "one").unwrap();
    wait_idle(&engine, "a1");
    let _ = rx.try_iter().count();
    engine.set_model("a1", None).unwrap();
    engine.submit("a1", "two").unwrap();
    wait_idle(&engine, "a1");
    engine.set_profile("a1", "worker").unwrap();
    engine.submit("a1", "three").unwrap();
    wait_idle(&engine, "a1");
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0]["model"], "special-model");
    assert_eq!(reqs[1]["model"], "beam-contributor");
    assert_eq!(reqs[2]["model"], "hy4-flash");
}
