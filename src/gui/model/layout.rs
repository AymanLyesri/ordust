use super::Action;
use std::path::PathBuf;

pub const HELP: &str = "Shift+Enter newline | Up/Down prompt history | @file/@agent mentions | drop folder adds workspace | Tab focus | ←/→ collapse | Up/Down j/k | PgUp/PgDn | wheel | drag select | Ctrl+C copy | Ctrl+F / search | h sessions (type / search, d delete, r rename, e export) | Ctrl+N new session | / opens command popover (Up/Down Tab Enter Esc) | /new /clear /compact /model /export /verify /land /theme /font /help | n spawn child | S stop subtree | r rename | e export | w new | + pick folder | m rename workspace | − double-click remove workspace | X remove workspace | g worktree | o open editor | s workspace prompt | A acceptance cmd | v verify | l land | t theme | Ctrl+=/- font | c compact | x remove | y/n approve | Enter | Esc | Ctrl-D quit";

pub const SIDEBAR_WIDTH: f32 = 300.0;
pub const HEADER_HEIGHT: f32 = 44.0;
pub const ROW_HEIGHT: f32 = 30.0;
pub const AGENT_ROW_HEIGHT: f32 = 42.0;
pub const ARROW_WIDTH: f32 = 26.0;
pub const CARD_HEADER_HEIGHT: f32 = 40.0;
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
