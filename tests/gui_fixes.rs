use crate::common;

use common::{sandbox, FakeServer, Reply};
use ordust::gui::model::{
    hit_test, status_bar_text, wheel_scroll_lines, Action, ClickTarget, GuiState, InputAction,
    KeyInput, LayoutGeometry, TreeRow, WORKSPACE_REMOVE_RIGHT, WORKSPACE_REMOVE_WIDTH,
};
use ordust::{load_state, save_state, Engine, EngineEvent};

const CAP: usize = 60_000;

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

fn key(k: &str) -> KeyInput {
    KeyInput { key: k.into(), control: false, alt: false, shift: false }
}

fn row_y(rows: &[TreeRow], idx: usize) -> f32 {
    let mut y = 44.0;
    for r in rows.iter().take(idx) {
        y += match r { TreeRow::Agent { .. } => 42.0, _ => 30.0 };
    }
    y + 5.0
}

fn two_ws_state() -> ordust::State {
    let mk = |id: &str, name: &str, wid: &str| ordust::Agent {
        id: id.into(), name: name.into(), parent_id: None, workspace: wid.into(),
        cwd: format!("/work/{}", name), status: "idle".into(),
        session_file: format!("/tmp/ordust-scratch/{}.jsonl", id), created: 1,
        prompt_tokens: 0, completion_tokens: 0, pending_question: None,
        pending_approval: None, token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(),
    };
    ordust::State {
        ui: Default::default(),
        workspaces: vec![
            ordust::Workspace { id: "w1".into(), name: "proj".into(), path: "/work/proj".into(), system_prompt: None, acceptance_cmd: None, verify: None },
            ordust::Workspace { id: "w2".into(), name: "other".into(), path: "/work/other".into(), system_prompt: None, acceptance_cmd: None, verify: None },
        ],
        agents: vec![mk("a1", "root", "w1"), mk("a2", "kid", "w1"), mk("b1", "other-root", "w2")],
    }
}

#[test]
fn wheel_delta_sign_is_inverted_for_content_scrolling() {
    assert_eq!(wheel_scroll_lines(-20.0), 1);
    assert_eq!(wheel_scroll_lines(20.0), -1);
    assert_eq!(wheel_scroll_lines(-60.0), 3);
    assert_eq!(wheel_scroll_lines(40.0), -2);
    assert_eq!(wheel_scroll_lines(-5.0), 0);

    let sb = sandbox("wheel-sign");
    let mut view = GuiState::with_model(two_ws_state(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    for i in 0..20 {
        view.apply_event("a1", &EngineEvent::Notice(format!("line {}", i)));
    }
    assert!(view.auto_follow);
    view.scroll_transcript(wheel_scroll_lines(-60.0));
    assert_eq!(view.scroll, view.transcript_len());
    assert!(view.auto_follow);
    view.scroll_transcript(wheel_scroll_lines(60.0));
    assert_eq!(view.scroll, view.transcript_len() - 3);
    assert!(!view.auto_follow);
    view.scroll_transcript(-5);
    assert!(!view.auto_follow);
    view.scroll_transcript(5);
    assert!(!view.auto_follow);
    view.scroll_transcript(5);
    assert!(view.auto_follow);
}

fn slash_key(view: &mut GuiState, text: &str) -> Action {
    view.set_input(text.into());
    match view.handle_input_enter() {
        Some(InputAction::Slash(action)) => action,
        other => panic!("expected slash action for {}, got {:?}", text, other),
    }
}

#[test]
fn slash_commands_map_to_actions_and_status_without_sending() {
    let sb = sandbox("slash-actions");
    let srv = FakeServer::start(vec![Reply::sse(&[common::text_frame("unused", Some("stop"))])]);
    let state = two_ws_state();
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");

    assert_eq!(slash_key(&mut view, "/new"), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/clear"), Action::NewSession { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/compact"), Action::Compact { agent_id: "a1".into() });
    assert_eq!(slash_key(&mut view, "/model fancy-model"),
        Action::SetModel { agent_id: "a1".into(), model: Some("fancy-model".into()) });
    assert_eq!(slash_key(&mut view, "/model default"),
        Action::SetModel { agent_id: "a1".into(), model: None });
    assert_eq!(slash_key(&mut view, "/model reset"),
        Action::SetModel { agent_id: "a1".into(), model: None });
    assert_eq!(slash_key(&mut view, "/model"), Action::Redraw);
    assert!(view.status_line.contains("model: fake-model"), "{}", view.status_line);
    assert_eq!(slash_key(&mut view, "/oops"), Action::Redraw);
    assert!(view.status_line.contains("unknown command /oops"), "{}", view.status_line);
    assert!(view.status_line.contains("/model <name>"), "{}", view.status_line);
    assert!(view.input.is_empty());
    assert!(srv.requests().is_empty());
    assert_eq!(view.handle_key(key("enter")), Action::Redraw);
}

#[test]
fn submit_still_sends_normal_prompts_and_set_model_updates_status_bar() {
    let sb = sandbox("slash-submit");
    let state = two_ws_state();
    let (engine, rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    view.select_agent("a1");
    view.set_input("hello world".into());
    assert_eq!(view.handle_input_enter(), Some(InputAction::Submit { agent_id: "a1".into(), prompt: "hello world".into() }));
    assert_eq!(engine.set_model("a1", Some("fancy-model")).unwrap(), "fancy-model");
    let state2 = load_state(&sb.state).unwrap();
    view.refresh_state(state2);
    assert!(status_bar_text(&view).contains("fancy-model"), "{}", status_bar_text(&view));
    assert_eq!(engine.set_model("a1", None).unwrap(), "fake-model");
    view.refresh_state(load_state(&sb.state).unwrap());
    assert!(status_bar_text(&view).contains("fake-model"));
    drop(rx);
}

#[test]
fn minus_hit_test_arms_red_then_second_click_removes_workspace_and_agents() {
    let sb = sandbox("minus-remove");
    let state = two_ws_state();
    save_state(&sb.state, &state).unwrap();
    let (engine, _rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", CAP);
    let g = geom(view.rows.len());
    let x = g.sidebar_width - WORKSPACE_REMOVE_RIGHT - WORKSPACE_REMOVE_WIDTH / 2.0;

    assert_eq!(hit_test(x, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::WorkspaceRemoveButton(0));
    assert_eq!(hit_test(x, row_y(&view.rows, 4), &g, &view.rows), ClickTarget::WorkspaceRemoveButton(4));
    assert_eq!(hit_test(100.0, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::SidebarRow(0));
    assert_eq!(hit_test(10.0, row_y(&view.rows, 0), &g, &view.rows), ClickTarget::ToggleCollapse(0));

    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(0)), Action::Redraw);
    assert_eq!(view.armed_workspace_remove.as_deref(), Some("w1"));
    assert!(view.status_line.contains("click − again to remove workspace proj"), "{}", view.status_line);
    assert_eq!(view.click_target(ClickTarget::SidebarRow(4)), Action::Redraw);
    assert_eq!(view.armed_workspace_remove, None, "clicking elsewhere disarms");

    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(0)), Action::Redraw);
    assert_eq!(view.armed_workspace_remove.as_deref(), Some("w1"));
    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(4)), Action::Redraw);
    assert_eq!(view.armed_workspace_remove.as_deref(), Some("w2"), "clicking another − re-arms");
    assert!(view.status_line.contains("other"), "{}", view.status_line);

    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(4)), Action::RemoveWorkspace { workspace_id: "w2".into() });
    assert_eq!(view.armed_workspace_remove, None);
    engine.remove_workspace("w2").unwrap();
    view.refresh_state(load_state(&sb.state).unwrap());
    view.remove_workspace_from_view("w2");
    assert!(view.state.workspaces.iter().all(|w| w.id != "w2"));
    assert!(view.state.agents.iter().all(|a| a.workspace != "w2"));
    assert_eq!(view.rows.len(), 3);
}

#[test]
fn minus_first_click_then_second_removes_and_esc_disarms() {
    let sb = sandbox("minus-esc");
    let state = two_ws_state();
    save_state(&sb.state, &state).unwrap();
    let (engine, _rx) = Engine::new(common::config("http://127.0.0.1:1", CAP), state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", CAP);

    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(0)), Action::Redraw);
    assert_eq!(view.handle_key(key("escape")), Action::Redraw);
    assert_eq!(view.armed_workspace_remove, None);
    assert!(view.status_line.is_empty());

    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(0)), Action::Redraw);
    assert_eq!(view.click_target(ClickTarget::WorkspaceRemoveButton(0)),
        Action::RemoveWorkspace { workspace_id: "w1".into() });
    engine.remove_workspace("w1").unwrap();
    view.refresh_state(load_state(&sb.state).unwrap());
    view.remove_workspace_from_view("w1");
    assert_eq!(view.state.agents.len(), 1);
    assert_eq!(view.state.agents[0].id, "b1");
    assert_eq!(view.state.workspaces.len(), 1);
}

#[test]
fn keyboard_x_y_n_confirm_still_works() {
    let sb = sandbox("minus-keyboard");
    let mut view = GuiState::with_model(two_ws_state(), &sb.state, "fake-model", CAP);
    view.selected = 0;
    assert_eq!(view.handle_key(key("X")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove.as_deref(), Some("w1"));
    assert_eq!(view.handle_key(key("n")), Action::Redraw);
    assert_eq!(view.confirm_workspace_remove, None);
}
