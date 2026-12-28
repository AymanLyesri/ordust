use super::Action;
use std::path::PathBuf;

pub const SIDEBAR_WIDTH: f32 = 300.0;
pub const HEADER_HEIGHT: f32 = 44.0;
pub const ROW_HEIGHT: f32 = 30.0;
pub const AGENT_ROW_HEIGHT: f32 = 42.0;
pub const ARROW_WIDTH: f32 = 26.0;
pub const AGENT_MENU_WIDTH: f32 = 24.0;
pub const AGENT_MENU_RIGHT: f32 = 6.0;
pub const AGENT_PANEL_INDENT: f32 = 21.0;
pub const AGENT_NEST_INDENT: f32 = 14.0;
pub const CARD_MARGIN: f32 = 10.0;
pub const INPUT_HEIGHT: f32 = 56.0;
pub const STATUS_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutGeometry {
    pub sidebar_width: f32,
    pub header_height: f32,
    pub row_height: f32,
    pub arrow_width: f32,
    pub row_count: usize,
    pub input_top: f32,
    pub footer_top: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputAction {
    Submit { agent_id: String, prompt: String },
    Reply { agent_id: String, text: String },
    Approve { agent_id: String, allow: bool },
    NewWorkspace { path: PathBuf },
    SpawnChild { parent_id: String, name: String },
    Slash(Action),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}
