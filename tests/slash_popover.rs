use ordust::gui::model::{
    hit_test, hit_test_slash, Action, ClickTarget, Focus, GuiState, InputAction, KeyInput,
    LayoutGeometry, SLASH_COMMANDS, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH,
};
use ordust::{Agent, PendingApproval, State, Workspace};
use std::path::PathBuf;

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn agent(id: &str, name: &str, status: &str) -> Agent {
    Agent {
        id: id.into(),
        name: name.into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/work/proj".into(),
        status: status.into(),
        session_file: format!("/tmp/ordust-scratch/sessions/{}.jsonl", id),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: None, pending_options: Vec::new(),
        pending_approval: None,
        token_ratio: 1.0,
        model: None,
        last_tok_s: 0.0,
        cached_tokens: 0,
        reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    }
}

fn state() -> State {
    State {
        ui: Default::default(),
        workspaces: vec![Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: "/work/proj".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
        agents: vec![agent("a1", "root", "idle")],
    }
}

fn view(name: &str) -> GuiState {
    let root = sandbox(name);
    let mut v = GuiState::with_model(state(), &root, "fake-model", 60_000);
    v.select_agent("a1");
    v.focus = Focus::Input;
    v
}

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn type_text(v: &mut GuiState, text: &str) {
    for c in text.chars() {
        v.handle_key(key(&c.to_string()));
    }
}

fn geom(rows: usize) -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width: 300.0,
        header_height: 44.0,
        row_height: 30.0,
        arrow_width: 26.0,
        row_count: rows,
        input_top: 650.0,
        footer_top: 690.0,
    }
}

#[test]
fn typing_slash_opens_popover_with_filtered_items_and_descriptions() {
    let mut v = view("slash-open");
    assert!(!v.slash_popover_visible());
    assert_eq!(v.handle_key(key("/")), Action::Redraw);
    assert!(v.slash_open);
    assert!(v.slash_popover_visible());
    let items = v.slash_items();
    assert_eq!(items.len(), SLASH_COMMANDS.len());
    assert!(items.iter().all(|c| !c.description.is_empty()));
    let names: Vec<&str> = items.iter().map(|c| c.name).collect();
    assert_eq!(names[0], "/new");
    assert!(names.contains(&"/clear"));
    assert!(names.contains(&"/model"));
    assert!(names.contains(&"/reload"));
    assert!(names.contains(&"/help"));

    v.input.clear();
    v.set_input("/m".into());
    let items = v.slash_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "/model");
    assert!(v.slash_popover_visible());

    v.set_input("/c".into());
    let names: Vec<&str> = v.slash_items().iter().map(|c| c.name).collect();
    assert_eq!(names, vec!["/clear", "/compact"]);

    v.set_input("/model".into());
    assert_eq!(v.slash_items().len(), 1);
    v.set_input("/model deep".into());
    assert!(!v.slash_popover_visible());
    assert!(!v.slash_items().iter().any(|c| c.name == "/model"));
}

#[test]
fn popover_opens_only_for_slash_in_input_without_other_modes() {
    let mut v = view("slash-eligibility");
    v.set_input("hello".into());
    assert!(!v.slash_popover_visible());

    v.set_input("/".into());
    v.handle_key(key("backspace"));
    assert_eq!(v.input, "");
    assert!(!v.slash_popover_visible());
    assert!(!v.slash_open);

    v.set_input("/".into());
    assert!(v.slash_popover_visible());
    v.focus = Focus::Sidebar;
    assert!(!v.slash_popover_visible());
    assert_eq!(v.handle_key(key("/")), Action::Redraw);
    assert!(v.search_open);
    assert!(!v.slash_popover_visible());
    v.close_search();
    v.focus = Focus::Input;

    v.start_workspace_prompt();
    v.set_input("/new".into());
    assert!(!v.slash_popover_visible());
    v.cancel_input();
    v.focus = Focus::Input;

    v.set_input("/new".into());
    assert!(v.slash_popover_visible());
    v.state.agents[0].pending_approval = Some(PendingApproval {
        tool: "bash".into(),
        summary: "{}".into(),
    });
    v.rebuild_rows();
    assert!(!v.slash_popover_visible());
    v.state.agents[0].pending_approval = None;
    v.rebuild_rows();
    v.set_input("/new".into());
    assert!(v.slash_popover_visible());
}

#[test]
fn up_down_navigate_with_wrap_and_selection_is_highlighted() {
    let mut v = view("slash-nav");
    v.set_input("/".into());
    let len = v.slash_items().len();
    assert_eq!(v.slash_selected, 0);
    assert_eq!(v.handle_key(key("down")), Action::Redraw);
    assert_eq!(v.slash_selected, 1);
    assert_eq!(v.handle_key(key("up")), Action::Redraw);
    assert_eq!(v.slash_selected, 0);
    assert_eq!(v.handle_key(key("up")), Action::Redraw);
    assert_eq!(v.slash_selected, len - 1);
    assert_eq!(v.handle_key(key("down")), Action::Redraw);
    assert_eq!(v.slash_selected, 0);
    v.move_slash_selection(3);
    assert_eq!(v.slash_selected, 3);
    assert_eq!(v.selected_slash().unwrap().name, "/model");
}

#[test]
fn tab_accepts_and_enter_executes_exact_or_selected_command() {
    let mut v = view("slash-accept");
    type_text(&mut v, "/mo");
    assert!(v.slash_popover_visible());
    assert_eq!(v.handle_key(key("tab")), Action::Redraw);
    assert_eq!(v.input, "/model ");
    assert!(!v.slash_popover_visible());
    assert_eq!(v.focus, Focus::Input);

    v.set_input("/n".into());
    assert_eq!(v.handle_key(key("tab")), Action::Redraw);
    assert_eq!(v.input, "/new");
    assert!(!v.slash_popover_visible());
    assert_eq!(v.handle_key(key("enter")), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(v.input, "");

    v.set_input("/".into());
    assert_eq!(v.handle_key(key("enter")), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(v.input, "");

    v.set_input("/mo".into());
    assert_eq!(v.handle_key(key("enter")), Action::Redraw);
    assert_eq!(v.input, "/model ");
    assert!(!v.slash_popover_visible());

    type_text(&mut v, "m");
    v.set_input("/compact".into());
    assert_eq!(v.handle_key(key("enter")), Action::Compact { agent_id: "a1".into() });
    assert_eq!(v.input, "");

    type_text(&mut v, "/oops");
    assert_eq!(v.handle_key(key("enter")), Action::Redraw);
    assert!(v.status_line.contains("unknown command /oops"), "{}", v.status_line);
    assert!(v.status_line.contains("/help"), "{}", v.status_line);
}

#[test]
fn escape_closes_popover_first_and_keeps_input_then_clears() {
    let mut v = view("slash-esc");
    type_text(&mut v, "/ne");
    assert!(v.slash_popover_visible());
    assert_eq!(v.handle_key(key("escape")), Action::Redraw);
    assert_eq!(v.input, "/ne");
    assert!(!v.slash_popover_visible());
    assert_eq!(v.focus, Focus::Input);
    assert_eq!(v.handle_key(key("escape")), Action::Redraw);
    assert_eq!(v.input, "");
    assert_eq!(v.focus, Focus::Sidebar);
}

#[test]
fn slash_commands_export_verify_land_help_map_without_sending() {
    let mut v = view("slash-more");
    v.set_input("/export".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Export { agent_id: "a1".into() })));
    v.set_input("/verify".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::VerifyWorkspace { workspace_id: "w1".into() })));
    v.set_input("/land".into());
    match v.handle_input_enter() {
        Some(InputAction::Slash(Action::LandWorkspace { workspace_id, message })) => {
            assert_eq!(workspace_id, "w1");
            assert!(message.starts_with("ordust: land "), "{}", message);
        }
        other => panic!("unexpected {:?}", other),
    }
    v.set_input("/land fix all".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::LandWorkspace {
        workspace_id: "w1".into(),
        message: "fix all".into(),
    })));
    v.set_input("/help".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Redraw)));
    assert!(v.status_line.contains("/new") && v.status_line.contains("/help"), "{}", v.status_line);
    assert!(v.status_line.contains("/reload"), "{}", v.status_line);
    assert!(v.input.is_empty());
}

#[test]
fn slash_reload_maps_deferred_and_forced_actions_and_rejects_bad_args() {
    let mut v = view("slash-reload");
    v.set_input("/r".into());
    let names: Vec<&str> = v.slash_items().iter().map(|c| c.name).collect();
    assert_eq!(names, vec!["/reload"]);
    assert!(v.slash_popover_visible());
    let desc = v.slash_items()[0].description;
    assert!(desc.contains("when idle") && desc.contains("now"), "{}", desc);

    v.set_input("/reload".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: false })));
    v.set_input("/reload now".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: true })));
    v.set_input("/reload force".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: true })));
    v.set_input("/reload NOW".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Reload { force: true })));

    v.set_input("/reload bogus".into());
    assert_eq!(v.handle_input_enter(), Some(InputAction::Slash(Action::Redraw)));
    assert!(v.status_line.contains("reload") && v.status_line.contains("unknown argument"), "{}", v.status_line);
    assert!(v.input.is_empty());
}

#[test]
fn hit_test_slash_maps_click_rows_and_delegates_outside_popover() {
    let mut v = view("slash-click");
    v.set_input("/".into());
    assert!(v.slash_popover_visible());
    let count = v.slash_items().len();
    let g = geom(v.rows.len());
    let left = g.sidebar_width + 10.0 + 1.0 + SLASH_LEFT;
    let top = g.input_top - count as f32 * SLASH_ROW_HEIGHT - SLASH_PAD * 2.0;
    let x = left + 50.0;
    assert!(x < left + SLASH_WIDTH);

    assert_eq!(
        hit_test_slash(x, top + SLASH_PAD + SLASH_ROW_HEIGHT * 2.0 + 5.0, &g, &v.rows, count),
        ClickTarget::SlashItem(2)
    );
    assert_eq!(
        hit_test_slash(x, top + SLASH_PAD + SLASH_ROW_HEIGHT * 3.0 + 5.0, &g, &v.rows, count),
        ClickTarget::SlashItem(3)
    );
    assert_eq!(hit_test_slash(x, 100.0, &g, &v.rows, count), hit_test(x, 100.0, &g, &v.rows));
    assert_eq!(hit_test_slash(400.0, 660.0, &g, &v.rows, count), ClickTarget::Input);
    assert_eq!(hit_test_slash(400.0, 660.0, &g, &v.rows, 0), ClickTarget::Input);
    assert_eq!(hit_test_slash(100.0, 100.0, &g, &v.rows, count), hit_test(100.0, 100.0, &g, &v.rows));

    assert_eq!(v.click_target(ClickTarget::SlashItem(2)), Action::Compact { agent_id: "a1".into() });
    assert_eq!(v.input, "");
    assert!(!v.slash_popover_visible());

    v.set_input("/".into());
    assert_eq!(v.click_target(ClickTarget::SlashItem(3)), Action::Redraw);
    assert_eq!(v.input, "/model ");
    assert!(!v.slash_popover_visible());
    assert_eq!(v.focus, Focus::Input);
    assert_eq!(v.click_target(ClickTarget::SlashItem(3)), Action::Redraw);
}
