use ordust::gui::model::{
    hit_test, Action, ClickTarget, Focus, GuiState, KeyInput, LayoutGeometry,
};
use ordust::gui::theme::{
    clamp_font_size, clamp_sidebar_width, Theme, ThemeMode, DARK_PALETTE, FONT_DEFAULT, FONT_MAX,
    FONT_MIN, LIGHT_PALETTE, SIDEBAR_MAX, SIDEBAR_MIN,
};
use ordust::{load_state, save_state, State, UiPrefs};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from("/tmp/ordust-scratch").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn key(name: &str, control: bool) -> KeyInput {
    KeyInput { key: name.into(), control, alt: false, shift: false }
}

fn geom() -> LayoutGeometry {
    LayoutGeometry {
        sidebar_width: 300.0,
        header_height: 44.0,
        row_height: 30.0,
        arrow_width: 26.0,
        row_count: 0,
        input_top: 650.0,
        footer_top: 690.0,
    }
}

#[test]
fn theme_modes_parse_toggle_and_palettes_differ() {
    assert_eq!(ThemeMode::default(), ThemeMode::Dark);
    assert_eq!(ThemeMode::parse(" Light ").unwrap(), ThemeMode::Light);
    assert!(ThemeMode::parse("blue").is_err());
    assert_eq!(ThemeMode::Dark.toggled(), ThemeMode::Light);
    assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
    assert_eq!(ThemeMode::Dark.as_str(), "dark");
    assert_ne!(DARK_PALETTE.bg, LIGHT_PALETTE.bg);
    assert_ne!(DARK_PALETTE.fg, LIGHT_PALETTE.fg);
    let dark = Theme::new(ThemeMode::Dark, FONT_DEFAULT);
    let light = Theme::new(ThemeMode::Light, FONT_DEFAULT);
    assert_ne!(dark.colors.bg, light.colors.bg);
    assert_ne!(dark.colors.card_bg, light.colors.card_bg);
    assert_eq!(dark.colors.fg, gpui::rgb(DARK_PALETTE.fg).into());
}

#[test]
fn font_size_and_sidebar_width_clamp() {
    assert_eq!(clamp_font_size(0.0), FONT_MIN);
    assert_eq!(clamp_font_size(100.0), FONT_MAX);
    assert_eq!(clamp_font_size(f32::NAN), FONT_DEFAULT);
    assert_eq!(clamp_sidebar_width(1.0), SIDEBAR_MIN);
    assert_eq!(clamp_sidebar_width(9999.0), SIDEBAR_MAX);
    assert_eq!(clamp_sidebar_width(f32::NAN), 300.0);
    let mut view = GuiState::with_model(State::default(), &scratch("ds-clamp"), "m", 1000);
    assert_eq!(view.theme_mode, ThemeMode::Dark);
    assert_eq!(view.font_size, FONT_DEFAULT);
    assert_eq!(view.sidebar_width, 300.0);
    view.adjust_font(100.0);
    assert_eq!(view.font_size, FONT_MAX);
    view.set_sidebar_width(100.0);
    assert_eq!(view.sidebar_width, SIDEBAR_MIN);
    assert_eq!(view.state.ui.sidebar_width, Some(SIDEBAR_MIN));
    assert_eq!(view.state.ui.font_size, Some(FONT_MAX));
    view.reset_font();
    assert_eq!(view.font_size, FONT_DEFAULT);
}

#[test]
fn theme_toggle_and_prefs_persist_in_state() {
    let dir = scratch("ds-persist");
    let mut view = GuiState::with_model(State::default(), &dir, "m", 1000);
    assert_eq!(view.toggle_theme(), ThemeMode::Light);
    assert_eq!(view.state.ui.theme, "light");
    view.set_font_raw("18").unwrap();
    assert_eq!(view.font_size, 18.0);
    view.set_sidebar_width(360.0);
    view.sync_ui_prefs();
    save_state(&dir, &view.state).unwrap();
    let loaded = load_state(&dir).unwrap();
    assert_eq!(loaded.ui.theme, "light");
    assert_eq!(loaded.ui.font_size, Some(18.0));
    assert_eq!(loaded.ui.sidebar_width, Some(360.0));
    let reloaded = GuiState::with_model(loaded, &dir, "m", 1000);
    assert_eq!(reloaded.theme_mode, ThemeMode::Light);
    assert_eq!(reloaded.font_size, 18.0);
    assert_eq!(reloaded.sidebar_width, 360.0);
    assert_eq!(reloaded.theme().mode, ThemeMode::Light);
}

#[test]
fn legacy_state_without_ui_defaults_to_dark() {
    let dir = scratch("ds-legacy");
    std::fs::write(dir.join("state.json"), "{\"agents\":[],\"workspaces\":[]}").unwrap();
    let state = load_state(&dir).unwrap();
    assert_eq!(state.ui, UiPrefs::default());
    assert_eq!(state.ui.theme, "dark");
    let view = GuiState::with_model(state, &dir, "m", 1000);
    assert_eq!(view.theme_mode, ThemeMode::Dark);
    assert_eq!(view.font_size, FONT_DEFAULT);
}

#[test]
fn slash_theme_and_font_commands_map_to_actions() {
    let dir = scratch("ds-slash");
    let mut view = GuiState::with_model(State::default(), &dir, "m", 1000);
    view.focus = Focus::Input;
    view.set_input("/theme light".into());
    assert_eq!(
        view.handle_input_enter(),
        Some(ordust::gui::model::InputAction::Slash(Action::SetTheme { raw: "light".into() }))
    );
    view.set_input("/theme".into());
    assert_eq!(
        view.handle_input_enter(),
        Some(ordust::gui::model::InputAction::Slash(Action::SetTheme { raw: "".into() }))
    );
    view.set_input("/font +".into());
    assert_eq!(
        view.handle_input_enter(),
        Some(ordust::gui::model::InputAction::Slash(Action::SetFont { raw: "+".into() }))
    );
}

#[test]
fn keyboard_and_footer_buttons_map_to_theme_and_font_actions() {
    let dir = scratch("ds-keys");
    let mut view = GuiState::with_model(State::default(), &dir, "m", 1000);
    view.focus = Focus::Sidebar;
    assert_eq!(view.handle_key(key("t", false)), Action::SetTheme { raw: "toggle".into() });
    assert_eq!(view.handle_key(key("=", true)), Action::SetFont { raw: "+".into() });
    assert_eq!(view.handle_key(key("+", true)), Action::SetFont { raw: "+".into() });
    assert_eq!(view.handle_key(key("-", true)), Action::SetFont { raw: "-".into() });
    assert_eq!(view.handle_key(key("0", true)), Action::SetFont { raw: "reset".into() });
    assert_eq!(hit_test(10.0, 700.0, &geom(), &view.rows), ClickTarget::ThemeButton);
    assert_eq!(hit_test(40.0, 700.0, &geom(), &view.rows), ClickTarget::FontSmallerButton);
    assert_eq!(hit_test(70.0, 700.0, &geom(), &view.rows), ClickTarget::FontLargerButton);
    assert_eq!(hit_test(100.0, 700.0, &geom(), &view.rows), ClickTarget::InspectButton);
    assert_eq!(hit_test(150.0, 700.0, &geom(), &view.rows), ClickTarget::None);
    assert_eq!(view.click_target(ClickTarget::ThemeButton), Action::SetTheme { raw: "toggle".into() });
    assert_eq!(view.click_target(ClickTarget::FontLargerButton), Action::SetFont { raw: "+".into() });
    assert_eq!(view.click_target(ClickTarget::FontSmallerButton), Action::SetFont { raw: "-".into() });
}

#[test]
fn font_and_theme_setters_reject_bad_input() {
    let dir = scratch("ds-bad");
    let mut view = GuiState::with_model(State::default(), &dir, "m", 1000);
    assert!(view.set_theme_mode("neon").is_err());
    assert_eq!(view.theme_mode, ThemeMode::Dark);
    assert!(view.set_font_raw("big").is_err());
    assert_eq!(view.font_size, FONT_DEFAULT);
    assert_eq!(view.set_theme_mode("toggle").unwrap(), ThemeMode::Light);
    assert_eq!(view.set_theme_mode("toggle").unwrap(), ThemeMode::Dark);
    assert_eq!(view.set_font_raw("bigger").unwrap(), FONT_DEFAULT + 1.0);
    assert_eq!(view.set_font_raw("smaller").unwrap(), FONT_DEFAULT);
    assert_eq!(view.set_font_raw("reset").unwrap(), FONT_DEFAULT);
}
