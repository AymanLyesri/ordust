use gpui::{px, rgb, App, Hsla, Window};
use serde::{Deserialize, Serialize};

pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 6.0;
pub const RADIUS_LG: f32 = 8.0;
pub const FONT_DEFAULT: f32 = 16.0;
pub const FONT_MIN: f32 = 12.0;
pub const FONT_MAX: f32 = 22.0;
pub const FONT_STEP: f32 = 1.0;
pub const SIDEBAR_MIN: f32 = 220.0;
pub const SIDEBAR_MAX: f32 = 520.0;
pub const STATUS_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dark" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            _ => Err("expected dark or light".into()),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn toggled(&self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: u32,
    pub sidebar_bg: u32,
    pub card_bg: u32,
    pub border: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub selected: u32,
    pub hover: u32,
    pub user_bg: u32,
    pub tool_bg: u32,
    pub working: u32,
    pub done: u32,
    pub error: u32,
    pub warn: u32,
    pub overlay: u32,
    pub overlay_alpha: f32,
    pub code_bg: u32,
    pub match_bg: u32,
    pub match_current_bg: u32,
    pub selection_bg: u32,
    pub on_color: u32,
    pub danger_bg: u32,
    pub danger_hover: u32,
    pub primary_bg: u32,
    pub primary_hover: u32,
    pub button_fg: u32,
}

pub const DARK_PALETTE: Palette = Palette {
    bg: 0x0d0f12,
    sidebar_bg: 0x111317,
    card_bg: 0x15181d,
    border: 0x272c34,
    fg: 0xe6e8eb,
    muted: 0x9ba3ae,
    accent: 0x6ea8fe,
    selected: 0x252b35,
    hover: 0x1c2129,
    user_bg: 0x1b2028,
    tool_bg: 0x181c23,
    working: 0xefb44f,
    done: 0x4ec98b,
    error: 0xf06a6a,
    warn: 0xefb44f,
    overlay: 0x000000,
    overlay_alpha: 0.55,
    code_bg: 0x101318,
    match_bg: 0x3c301c,
    match_current_bg: 0x554321,
    selection_bg: 0x2c3c52,
    on_color: 0x0d0f12,
    danger_bg: 0xc63c3c,
    danger_hover: 0xd94b4b,
    primary_bg: 0x2f6fde,
    primary_hover: 0x3f80f0,
    button_fg: 0xffffff,
};

pub const LIGHT_PALETTE: Palette = Palette {
    bg: 0xf4f6f9,
    sidebar_bg: 0xeceff3,
    card_bg: 0xffffff,
    border: 0xd5dbe3,
    fg: 0x1c2128,
    muted: 0x556070,
    accent: 0x1754c2,
    selected: 0xd9e5f9,
    hover: 0xe7ecf3,
    user_bg: 0xedf3fd,
    tool_bg: 0xf1f3f6,
    working: 0x8a4e05,
    done: 0x0e6835,
    error: 0xb71c1c,
    warn: 0x8a4e05,
    overlay: 0x0b1220,
    overlay_alpha: 0.35,
    code_bg: 0xf5f7fa,
    match_bg: 0xfde68a,
    match_current_bg: 0xf6b02b,
    selection_bg: 0xbcd7fb,
    on_color: 0xffffff,
    danger_bg: 0xb71c1c,
    danger_hover: 0xc62828,
    primary_bg: 0x1d5fd1,
    primary_hover: 0x2f6fde,
    button_fg: 0xffffff,
};

pub fn palette(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Dark => DARK_PALETTE,
        ThemeMode::Light => LIGHT_PALETTE,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub bg: Hsla,
    pub sidebar_bg: Hsla,
    pub card_bg: Hsla,
    pub border: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub selected: Hsla,
    pub hover: Hsla,
    pub user_bg: Hsla,
    pub tool_bg: Hsla,
    pub working: Hsla,
    pub done: Hsla,
    pub error: Hsla,
    pub warn: Hsla,
    pub overlay: Hsla,
    pub code_bg: Hsla,
    pub match_bg: Hsla,
    pub match_current_bg: Hsla,
    pub selection_bg: Hsla,
    pub on_color: Hsla,
    pub danger_bg: Hsla,
    pub danger_hover: Hsla,
    pub primary_bg: Hsla,
    pub primary_hover: Hsla,
    pub button_fg: Hsla,
}

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn diff_color(p: Palette, class: crate::diff::DiffClass) -> u32 {
    use crate::diff::DiffClass;
    match class {
        DiffClass::Added => p.done,
        DiffClass::Deleted => p.error,
        DiffClass::Modified => p.accent,
        DiffClass::Context | DiffClass::Header => p.muted,
    }
}

fn component_mode(mode: ThemeMode) -> gpui_component::ThemeMode {
    match mode {
        ThemeMode::Dark => gpui_component::ThemeMode::Dark,
        ThemeMode::Light => gpui_component::ThemeMode::Light,
    }
}

fn build(p: Palette) -> Colors {
    let overlay = match gpui::Hsla::from(gpui::Rgba::from(rgb(p.overlay))) {
        mut c => {
            c.a = p.overlay_alpha;
            c
        }
    };
    Colors {
        bg: color(p.bg),
        sidebar_bg: color(p.sidebar_bg),
        card_bg: color(p.card_bg),
        border: color(p.border),
        fg: color(p.fg),
        muted: color(p.muted),
        accent: color(p.accent),
        selected: color(p.selected),
        hover: color(p.hover),
        user_bg: color(p.user_bg),
        tool_bg: color(p.tool_bg),
        working: color(p.working),
        done: color(p.done),
        error: color(p.error),
        warn: color(p.warn),
        overlay,
        code_bg: color(p.code_bg),
        match_bg: color(p.match_bg),
        match_current_bg: color(p.match_current_bg),
        selection_bg: color(p.selection_bg),
        on_color: color(p.on_color),
        danger_bg: color(p.danger_bg),
        danger_hover: color(p.danger_hover),
        primary_bg: color(p.primary_bg),
        primary_hover: color(p.primary_hover),
        button_fg: color(p.button_fg),
    }
}

pub fn clamp_font_size(v: f32) -> f32 {
    if v.is_finite() { v.clamp(FONT_MIN, FONT_MAX) } else { FONT_DEFAULT }
}

pub fn clamp_sidebar_width(v: f32) -> f32 {
    if v.is_finite() { v.clamp(SIDEBAR_MIN, SIDEBAR_MAX) } else { super::model::SIDEBAR_WIDTH }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub mode: ThemeMode,
    pub colors: Colors,
    pub font_size: f32,
}

impl Theme {
    pub fn new(mode: ThemeMode, font_size: f32) -> Self {
        let p = palette(mode);
        Self { mode, colors: build(p), font_size: clamp_font_size(font_size) }
    }

    pub fn from_prefs(theme: &str, font_size: Option<f32>) -> Self {
        let mode = ThemeMode::parse(theme).unwrap_or_default();
        Self::new(mode, font_size.unwrap_or(FONT_DEFAULT))
    }

    pub fn status_color(&self, status: &str) -> Hsla {
        match status {
            "working" => self.colors.accent,
            "done" => self.colors.done,
            "error" => self.colors.error,
            "blocked" | "paused" => self.colors.warn,
            _ => self.colors.muted,
        }
    }

    pub fn apply(&self, window: &mut Window, cx: &mut App) {
        let mode = component_mode(self.mode);
        gpui_component::Theme::change(mode, Some(window), cx);
        let c = self.colors;
        let t = gpui_component::Theme::global_mut(cx);
        t.colors.background = c.bg;
        t.colors.foreground = c.fg;
        t.colors.border = c.border;
        t.colors.secondary = c.sidebar_bg;
        t.colors.accent = c.selected;
        t.colors.muted_foreground = c.muted;
        t.colors.input = c.card_bg;
        t.colors.sidebar = c.sidebar_bg;
        t.colors.sidebar_accent = c.selected;
        t.colors.sidebar_border = c.border;
        t.colors.selection = c.selection_bg;
        t.colors.primary = c.primary_bg;
        t.colors.danger = c.danger_bg;
        t.font_size = px(self.font_size);
        t.mono_font_size = px(self.font_size);
        window.set_rem_size(px(self.font_size));
    }

    pub fn apply_app(&self, cx: &mut App) {
        let mode = component_mode(self.mode);
        gpui_component::Theme::change(mode, None, cx);
        let c = self.colors;
        let t = gpui_component::Theme::global_mut(cx);
        t.colors.background = c.bg;
        t.colors.foreground = c.fg;
        t.colors.border = c.border;
        t.colors.secondary = c.sidebar_bg;
        t.colors.accent = c.selected;
        t.colors.muted_foreground = c.muted;
        t.colors.input = c.card_bg;
        t.colors.sidebar = c.sidebar_bg;
        t.colors.sidebar_accent = c.selected;
        t.colors.sidebar_border = c.border;
        t.colors.selection = c.selection_bg;
        t.font_size = px(self.font_size);
        t.mono_font_size = px(self.font_size);
    }
}
