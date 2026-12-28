pub mod components;
pub mod model;
pub mod notify;
pub mod theme;
mod view;

pub use model::GuiState;
pub use theme::{Theme, ThemeMode};
pub use view::{clean_selected_text, external_session_changes, GuiView};

use crate::gui::model::window_title;
use crate::{control, reconcile_stale_status, Config, Engine};
use gpui::{px, size, App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub fn gui_main(config: Config, state_dir: PathBuf) -> Result<(), String> {
    let state = reconcile_stale_status(&state_dir)?;
    let ui_theme = Theme::from_prefs(&state.ui.theme, state.ui.font_size);
    let (engine, rx) = Engine::new(config.clone(), state.clone(), state_dir.clone());
    let engine = Arc::new(engine);
    let rx = Arc::new(Mutex::new(rx));
    let control_listener = control::bind(&state_dir)?;
    let close_state_dir = state_dir.clone();

    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let quit_engine = Arc::clone(&engine);
        cx.on_window_closed(move |cx, _window| {
            quit_engine.cancel_all();
            control::cleanup(&close_state_dir);
            if cx.windows().is_empty() {
                cx.quit();
            }
        }).detach();
        let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
        let view_config = config.clone();
        let view_state_dir = state_dir.clone();
        let view_state = state.clone();
        let view_engine = engine.clone();
        let view_rx = rx.clone();
        let view_control = Some(control_listener);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(window_title(&state).into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| {
                ui_theme.apply(window, cx);
                cx.new(|cx| GuiView::new(
                    window,
                    cx,
                    &view_config,
                    &view_state_dir,
                    view_state,
                    view_engine,
                    view_rx,
                    view_control,
                ))
            },
        ).detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
