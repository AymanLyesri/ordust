use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ordust::{Agent, EngineEvent, State, TuiState, Workspace};
use ratatui::{backend::TestBackend, buffer::Buffer, Terminal};
use std::fs;
use std::path::{Path, PathBuf};

fn buffer_text(buf: &Buffer) -> String {
    (0..buf.area.height).map(|y| {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>()
    }).collect::<Vec<_>>().join("\n")
}

fn row_text(buf: &Buffer, y: u16, from: u16, to: u16) -> String {
    (from..to).map(|x| buf[(x, y)].symbol()).collect()
}

fn agent(id: &str, name: &str, parent_id: Option<&str>, ws: &str, state: &Path) -> Agent {
    Agent {
        id: id.into(),
        name: name.into(),
        parent_id: parent_id.map(str::to_string),
        workspace: ws.into(),
        cwd: "/tmp/ordust-scratch".into(),
        status: "idle".into(),
        session_file: state.join("sessions").join(format!("{}.jsonl", id)).display().to_string(),
        created: 1,
    }
}

fn sandbox(name: &str) -> PathBuf {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sessions")).unwrap();
    root
}

fn fixture(state_dir: &Path) -> State {
    State {
        workspaces: vec![
            Workspace { id: "w1".into(), name: "proj".into(), path: "/tmp/ordust-scratch/proj".into() },
            Workspace { id: "w2".into(), name: "other".into(), path: "/tmp/ordust-scratch/other".into() },
        ],
        agents: vec![
            agent("a1", "root-name", None, "w1", state_dir),
            agent("a2", "kid-name", Some("a1"), "w1", state_dir),
            agent("b1", "other-root", None, "w2", state_dir),
        ],
    }
}

#[test]
fn separator_spans_full_height_and_input_footer_stay_in_content() {
    let state_dir = sandbox("mouse-layout");
    let mut view = TuiState::with_model(fixture(&state_dir), &state_dir, "fake-model");
    view.input = "HELLO_INPUT".into();
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let text = buffer_text(&buf);

    let sep_x = 30;
    for y in 0..buf.area.height {
        assert_eq!(buf[(sep_x, y)].symbol(), "│", "separator missing at row {}", y);
    }

    let input_row = 28;
    let footer_row = 29;
    assert!(row_text(&buf, input_row, sep_x + 1, 100).contains("HELLO_INPUT"), "{}", text);
    assert!(row_text(&buf, footer_row, sep_x + 1, 100).contains("model: fake-model"), "{}", text);
    assert!(row_text(&buf, footer_row, sep_x + 1, 100).contains("mouse"), "{}", text);
    for y in [input_row, footer_row] {
        let left = row_text(&buf, y, 0, sep_x);
        assert!(!left.contains("HELLO_INPUT"), "input leaked into sidebar row {}: {}", y, left);
        assert!(!left.contains("model:"), "footer leaked into sidebar row {}: {}", y, left);
    }
    let _ = fs::remove_dir_all(&state_dir);
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

fn wheel(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

#[test]
fn mouse_click_selects_workspace_and_agent_rows() {
    let state_dir = sandbox("mouse-click");
    let mut view = TuiState::with_model(fixture(&state_dir), &state_dir, "fake-model");
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();
    assert_eq!(view.rows.len(), 5);

    assert_eq!(view.handle_mouse(left_click(5, 3)), ordust::tui::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "b1");
    assert_eq!(view.selected, 4);
    assert_eq!(view.selected_agent().unwrap().workspace, "w2");
    assert!(!view.in_input());

    assert_eq!(view.handle_mouse(left_click(5, 2)), ordust::tui::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a2");
    assert_eq!(view.selected, 2);

    assert_eq!(view.handle_mouse(left_click(5, 0)), ordust::tui::Action::Redraw);
    assert_eq!(view.selected_agent().unwrap().id, "a1");
    assert_eq!(view.selected, 1);
    let _ = fs::remove_dir_all(&state_dir);
}

#[test]
fn mouse_click_focuses_input_and_content() {
    let state_dir = sandbox("mouse-input");
    let mut view = TuiState::with_model(fixture(&state_dir), &state_dir, "fake-model");
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();

    assert_eq!(view.handle_mouse(left_click(40, 28)), ordust::tui::Action::Redraw);
    assert!(view.in_input());
    assert_eq!(view.handle_mouse(left_click(40, 5)), ordust::tui::Action::Redraw);
    assert!(!view.in_input());
    let _ = fs::remove_dir_all(&state_dir);
}

#[test]
fn mouse_wheel_scrolls_transcript_with_same_bounds_as_keys() {
    let state_dir = sandbox("mouse-wheel");
    let mut view = TuiState::with_model(fixture(&state_dir), &state_dir, "fake-model");
    for i in 0..40 {
        view.apply_event("a1", &EngineEvent::TextDelta(format!("line-{}\n", i)));
    }
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| view.render(frame)).unwrap();

    assert_eq!(view.handle_mouse(wheel(MouseEventKind::ScrollUp, 40, 5)), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 0);
    assert_eq!(view.handle_mouse(wheel(MouseEventKind::ScrollDown, 40, 5)), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 5);
    assert_eq!(view.handle_mouse(wheel(MouseEventKind::ScrollDown, 40, 5)), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 10);
    assert_eq!(view.handle_mouse(wheel(MouseEventKind::ScrollUp, 40, 5)), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 5);
    assert_eq!(view.handle_mouse(wheel(MouseEventKind::ScrollDown, 5, 5)), ordust::tui::Action::None);
    assert_eq!(view.scroll, 5);

    let key = KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE);
    assert_eq!(view.handle_key(key), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 10);
    assert_eq!(view.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)), ordust::tui::Action::Redraw);
    assert_eq!(view.scroll, 5);
    let _ = fs::remove_dir_all(&state_dir);
}
