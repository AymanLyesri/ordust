use crate::{create_workspace, reconcile_stale_status, Config, Engine, EngineEvent};
use crossterm::event::{self, Event};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::backend::Backend;
use ratatui::Terminal;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

mod state;
mod view;

pub use state::{Action, Focus, InputAction, TuiState};
pub use view::{TranscriptKind, TranscriptLine, TreeRow};

pub const HELP: &str = "Tab focus | j/k | PgUp/PgDn | mouse click/wheel | w new | Enter | Esc | q";

pub fn tui_main(config: Config, state_dir: PathBuf) -> Result<(), String> {
    let state = reconcile_stale_status(&state_dir)?;
    let (engine, rx) = Engine::new(config.clone(), state.clone(), state_dir.clone());
    let mut view = TuiState::with_model(state, &state_dir, &config.model);

    enable_raw_mode().map_err(|e| format!("cannot enable raw mode: {}", e))?;
    let mut stdout = io::stdout();
    if let Err(e) = execute!(stdout, EnterAlternateScreen, EnableMouseCapture) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        return Err(format!("cannot enter alternate screen: {}", e));
    }
    let mut terminal = match Terminal::new(ratatui::backend::CrosstermBackend::new(stdout)) {
        Ok(t) => t,
        Err(e) => {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
            return Err(format!("cannot create terminal: {}", e));
        }
    };
    let result = tui_loop(&mut terminal, &mut view, &engine, &rx, &state_dir);
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableMouseCapture);
    let _ = terminal.show_cursor();
    result
}

fn tui_loop<B: Backend>(
    terminal: &mut Terminal<B>,
    view: &mut TuiState,
    engine: &Engine,
    rx: &mpsc::Receiver<(String, EngineEvent)>,
    state_dir: &Path,
) -> Result<(), String> {
    terminal.draw(|f| view.render(f)).map_err(|e| format!("cannot draw: {}", e))?;
    loop {
        let mut dirty = false;
        if event::poll(Duration::from_millis(50)).map_err(|e| format!("event poll failed: {}", e))? {
            if let Ok(ev) = event::read() {
                let action = match ev {
                    Event::Key(key) => view.handle_key(key),
                    Event::Mouse(mouse) => view.handle_mouse(mouse),
                    _ => Action::None,
                };
                match action {
                    Action::Quit => return Ok(()),
                    Action::None => {}
                    Action::Redraw => dirty = true,
                    Action::Submit { agent_id, prompt } => {
                        match engine.submit(&agent_id, &prompt) {
                            Ok(true) => view.status_line = format!("submitted to {}", view.state.agents.iter()
                                .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                            Ok(false) => view.status_line = "prompt queued until current turn ends".into(),
                            Err(e) => view.status_line = e,
                        }
                        dirty = true;
                    }
                    Action::NewWorkspace { path } => {
                        let mut state = engine.rt.state.lock().unwrap();
                        match create_workspace(state_dir, &mut state, &path) {
                            Ok(a) => {
                                view.refresh_state(state.clone());
                                view.select_agent(&a.id);
                                view.status_line = format!("created workspace {}", a.name);
                            }
                            Err(e) => view.status_line = e,
                        }
                        dirty = true;
                    }
                }
            }
        }
        let mut got_event = false;
        while let Ok((id, ev)) = rx.try_recv() {
            view.apply_event(&id, &ev);
            got_event = true;
        }
        if got_event {
            view.refresh_state(engine.rt.state.lock().unwrap().clone());
            dirty = true;
        }
        view.sync_queued(engine.queued_counts());
        if dirty {
            terminal.draw(|f| view.render(f)).map_err(|e| format!("cannot draw: {}", e))?;
        }
    }
}
