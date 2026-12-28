use super::{ClickTarget, GuiState};
use crate::gui::theme::{clamp_font_size, clamp_sidebar_width, Theme, ThemeMode, FONT_DEFAULT, FONT_STEP, SIDEBAR_MAX, SIDEBAR_MIN};

pub const FOOTER_BUTTON_WIDTH: f32 = 24.0;
pub const FOOTER_THEME_LEFT: f32 = 8.0;
pub const FOOTER_SMALLER_LEFT: f32 = 36.0;
pub const FOOTER_LARGER_LEFT: f32 = 64.0;
pub const FOOTER_INSPECT_LEFT: f32 = 92.0;
pub const FOOTER_INSPECT_WIDTH: f32 = 48.0;

pub fn footer_target(x: f32) -> ClickTarget {
    let button = |left: f32, width: f32| x >= left && x < left + width;
    if button(FOOTER_INSPECT_LEFT, FOOTER_INSPECT_WIDTH) {
        ClickTarget::InspectButton
    } else if button(FOOTER_THEME_LEFT, FOOTER_BUTTON_WIDTH) {
        ClickTarget::ThemeButton
    } else if button(FOOTER_SMALLER_LEFT, FOOTER_BUTTON_WIDTH) {
        ClickTarget::FontSmallerButton
    } else if button(FOOTER_LARGER_LEFT, FOOTER_BUTTON_WIDTH) {
        ClickTarget::FontLargerButton
    } else {
        ClickTarget::None
    }
}

impl GuiState {
    pub fn toggle_inspect(&mut self) -> bool {
        self.inspect_mode = !self.inspect_mode;
        self.status_line.clear();
        self.inspect_mode
    }
}

impl GuiState {
    pub fn theme(&self) -> Theme {
        Theme::new(self.theme_mode, self.font_size)
    }

    pub fn sync_ui_prefs(&mut self) {
        self.state.ui.theme = self.theme_mode.as_str().to_string();
        self.state.ui.font_size = Some(self.font_size);
        self.state.ui.sidebar_width = Some(self.sidebar_width);
        let mut collapsed: Vec<String> = self.collapsed.iter().cloned().collect();
        collapsed.sort();
        self.state.ui.collapsed = collapsed;
        self.state.ui.selected_agent = self.selected_agent().map(|a| a.id.clone());
        self.state.ui.sidebar_scroll = self.sidebar_scroll;
    }

    pub fn set_sidebar_scroll(&mut self, value: f32) {
        let value = if value.is_finite() { value.max(0.0) } else { 0.0 };
        if (self.sidebar_scroll - value).abs() > 0.01 {
            self.sidebar_scroll = value;
            self.state.ui.sidebar_scroll = value;
        }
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
