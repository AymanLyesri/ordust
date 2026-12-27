use super::GuiState;
use crate::gui::theme::{clamp_font_size, clamp_sidebar_width, Theme, ThemeMode, FONT_DEFAULT, FONT_STEP, SIDEBAR_MAX, SIDEBAR_MIN};

pub const FOOTER_BUTTON_WIDTH: f32 = 24.0;
pub const FOOTER_THEME_LEFT: f32 = 8.0;
pub const FOOTER_SMALLER_LEFT: f32 = 36.0;
pub const FOOTER_LARGER_LEFT: f32 = 64.0;

impl GuiState {
    pub fn theme(&self) -> Theme {
        Theme::new(self.theme_mode, self.font_size)
    }

    pub fn sync_ui_prefs(&mut self) {
        self.state.ui.theme = self.theme_mode.as_str().to_string();
        self.state.ui.font_size = Some(self.font_size);
        self.state.ui.sidebar_width = Some(self.sidebar_width);
    }

    pub fn toggle_theme(&mut self) -> ThemeMode {
        self.theme_mode = self.theme_mode.toggled();
        self.sync_ui_prefs();
        self.theme_mode
    }

    pub fn set_theme_mode(&mut self, raw: &str) -> Result<ThemeMode, String> {
        let mode = match raw.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => self.theme_mode.toggled(),
            other => ThemeMode::parse(other)?,
        };
        self.theme_mode = mode;
        self.sync_ui_prefs();
        Ok(mode)
    }

    pub fn adjust_font(&mut self, delta: f32) -> f32 {
        self.font_size = clamp_font_size(self.font_size + delta);
        self.sync_ui_prefs();
        self.font_size
    }

    pub fn reset_font(&mut self) -> f32 {
        self.font_size = FONT_DEFAULT;
        self.sync_ui_prefs();
        self.font_size
    }

    pub fn set_font_raw(&mut self, raw: &str) -> Result<f32, String> {
        match raw.trim() {
            "+" | "bigger" | "up" => Ok(self.adjust_font(FONT_STEP)),
            "-" | "smaller" | "down" => Ok(self.adjust_font(-FONT_STEP)),
            "" | "reset" | "default" => Ok(self.reset_font()),
            other => {
                let n: f32 = other.parse().map_err(|_| "expected a number, +, -, or reset".to_string())?;
                self.font_size = clamp_font_size(n);
                self.sync_ui_prefs();
                Ok(self.font_size)
            }
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32) -> f32 {
        self.sidebar_width = clamp_sidebar_width(width);
        self.state.ui.sidebar_width = Some(self.sidebar_width);
        self.sidebar_width
    }

    pub fn sidebar_bounds() -> (f32, f32) {
        (SIDEBAR_MIN, SIDEBAR_MAX)
    }
}
