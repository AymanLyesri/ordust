pub mod model;
pub mod notify;
mod view;

pub use model::GuiState;
pub use view::GuiView;

use crate::{reconcile_stale_status, Config, Engine};
use gpui::{px, rgb, size, App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub fn gui_main(config: Config, state_dir: PathBuf) -> Result<(), String> {
    let state = reconcile_stale_status(&state_dir)?;
    let (engine, rx) = Engine::new(config.clone(), state.clone(), state_dir.clone());
    let engine = Arc::new(engine);
    let rx = Arc::new(Mutex::new(rx));

    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);
        let theme = gpui_component::Theme::global_mut(cx);
        theme.colors.background = rgb(0x0d0f12).into();
        theme.colors.foreground = rgb(0xe6e8eb).into();
        theme.colors.border = rgb(0x272c34).into();
        theme.colors.secondary = rgb(0x111317).into();
        theme.colors.accent = rgb(0x252b35).into();
        theme.colors.muted_foreground = rgb(0x8b929c).into();
        theme.colors.input = rgb(0x15181d).into();
        theme.colors.sidebar = rgb(0x111317).into();
        theme.colors.sidebar_accent = rgb(0x252b35).into();
        theme.colors.sidebar_border = rgb(0x272c34).into();
        cx.on_window_closed(|cx, _window| {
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
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("ordust".into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| GuiView::new(
                    window,
                    cx,
                    &view_config,
                    &view_state_dir,
                    view_state,
                    view_engine,
                    view_rx,
                ))
            },
        ).detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
