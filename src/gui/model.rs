mod action;
mod click; mod empty;
pub mod command_palette;
pub(crate) mod context_menu;
mod controls;
mod diff_view; mod display;
mod events;
mod input;
mod input_history;
pub mod inspect;
pub mod keymap;
mod keys;
mod layout;
mod mention;
mod message_layout;
mod model_picker;
mod prefs;
mod queue;
mod remove;
mod search;
mod selection;
mod sessions;
mod slash;
mod spinner;
mod title;
mod tool_ux;
mod tree;
mod transcript;
mod transcript_list;
mod workspaces;
pub use action::Action;
pub use super::notify::{notification_target, send_notification, Notification, NotificationTracker};
pub use queue::format_queue_detail; pub use empty::{empty_state_hints, empty_state_rows};
pub use title::window_title;
pub use click::{ClickTarget, Focus};
pub use command_palette::{PaletteCommand, PALETTE_COMMANDS, PALETTE_ROW_HEIGHT, PALETTE_WIDTH, HELP_WIDTH, HELP_ROW_HEIGHT};
pub use keymap::{bindings_for, help_text, question_key_captures, sidebar_keys, KeyBinding, HELP, KEYMAP, SECTIONS};
pub use context_menu::{ContextItem, ContextMenu, CONTEXT_MENU_HINT_HEIGHT, CONTEXT_MENU_PAD, CONTEXT_MENU_ROW_HEIGHT, CONTEXT_MENU_WIDTH};
pub use diff_view::{diff_collapse_plan, DIFF_COLLAPSE_LINES};
pub use display::{is_markdown_line, soft_break_long_tokens, SOFT_BREAK, SOFT_BREAK_CAP};
pub use message_layout::{is_right_aligned, message_prefix, USER_BUBBLE_MAX_WIDTH};
pub use transcript_list::{follow_list, new_list, scroll_by_user_keeps_follow, scroll_max_pixels, scroll_pixels_top, page_scroll_delta, reengage_follow, scroll_by_user, scroll_to_item, wheel_scroll_lines, TranscriptSync, SyncRow, PAGE_SCROLL_RATIO, TRANSCRIPT_OVERDRAW_PX};
pub use search::matching_lines;
pub use spinner::{format_tree_row_at, spinner_frame, status_glyph_at, tree_glyph_at, SPINNER_FRAMES};
pub use tree::{format_tree_row, git_branch, hit_test, needs_attention, status_glyph, tree_detail_line, tree_row_top, tree_rows, tree_waiting_text, verify_badge, waiting_descendants, TreeRow, MAX_TREE_TEXT, NERD_MONO_FONT, WAITING_GLYPH, WORKSPACE_ADD_RIGHT, WORKSPACE_ADD_WIDTH};
pub use transcript::{compact_path, context_bar, context_bar_level, context_percent, context_tokens, context_tokens_with_ratio, format_cache_hit, format_cost, item_at_y, line_bounds, messages_to_lines, messages_to_lines_with_map, phase_label, shorten, status_bar_hint, status_bar_parts, status_bar_text, tool_call_display, tool_color, TranscriptKind, TranscriptLine, BASH_TOOL_BG, LIVE_TOOL_OUTPUT_CAP};
pub use tool_ux::{is_destructive_command, line_needs_toggle, tool_needs_toggle, tool_preview, TOOL_PREVIEW_CHARS, TOOL_PREVIEW_LINES};
pub use slash::{hit_test_slash, SlashCommand, SLASH_COMMANDS, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH};
pub use model_picker::{ModelChoice, MODEL_ROW_HEIGHT};
pub use mention::{collect_mention_files, MentionItem, MENTION_LIMIT, MENTION_ROW_HEIGHT};
pub use inspect::{inspect_at, inspect_screen, InspectInfo, InspectRequest, INSPECT_HINT};
pub use prefs::{footer_target, FOOTER_BUTTON_WIDTH, FOOTER_INSPECT_LEFT, FOOTER_INSPECT_WIDTH, FOOTER_LARGER_LEFT, FOOTER_SMALLER_LEFT, FOOTER_THEME_LEFT};
pub use input_history::PROMPT_HISTORY_LIMIT;
pub use sessions::session_metadata;
pub use layout::{LayoutGeometry, InputAction, KeyInput, SIDEBAR_WIDTH, HEADER_HEIGHT, ROW_HEIGHT, AGENT_ROW_HEIGHT, AGENT_MENU_RIGHT, AGENT_MENU_WIDTH, AGENT_NEST_INDENT, AGENT_PANEL_INDENT, ARROW_WIDTH, CARD_MARGIN, INPUT_HEIGHT, STATUS_HEIGHT};
pub use crate::types::Phase;
pub use crate::{diff_stats, format_diff_entry, load_session_history, parse_unified_diff, save_state, unified_diff, Agent, DiffClass, DiffEntry, EngineEvent, Message, Pricing, SessionInfo, State, VerifyResult, Workspace};
use crate::gui::theme::{clamp_font_size, clamp_sidebar_width, ThemeMode, FONT_DEFAULT};
use gpui::ListState;
use sessions::agent_history;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
pub struct GuiState {
    pub state: State,
    pub transcripts: HashMap<String, Vec<TranscriptLine>>,
    pub history_tokens: HashMap<String, usize>,
    pub phases: HashMap<String, Phase>,
    pub rows: Vec<TreeRow>,
    pub collapsed: HashSet<String>,
    pub selected: usize,
    pub focus: Focus,
    pub input: String,
    pub answer_input: String,
    pub prompt_dir: Option<String>,
    pub prompt_workspace: Option<String>,
    pub transcript_list: ListState,
    pub transcript_sync: TranscriptSync,
    pub transcript_follow: bool,
    pub status_line: String,
    pub queued: HashMap<String, usize>,
    pub queued_prompts: HashMap<String, Vec<String>>,
    pub prompt_spawn_child: Option<String>,
    pub model: String,
    pub provider: String,
    pub context_cap: usize,
    pub selection: Option<(usize, usize)>,
    pub search_open: bool,
    pub search_query: String,
    pub search_index: usize,
    pub slash_open: bool,
    pub slash_selected: usize,
    pub history_open: bool,
    pub history_sessions: Vec<SessionInfo>,
    pub history_selected: usize,
    pub history_query: String,
    pub history_search: bool,
    pub history_rename: Option<String>,
    pub prompt_rename: Option<String>,
    pub prompt_ws_rename: Option<String>,
    pub confirm_workspace_remove: Option<String>,
    pub prompt_worktree: bool,
    pub prompt_acceptance_cmd: Option<String>,
    pub prompt_land: Option<String>,
    pub spinner_tick: usize,
    pub pricing: HashMap<String, Pricing>,
    pub theme_mode: ThemeMode,
    pub font_size: f32,
    pub sidebar_width: f32,
    pub model_picker_open: bool,
    pub model_picker_query: String,
    pub model_picker_selected: usize,
    pub model_choices: Vec<ModelChoice>,
    pub max_cost_usd: Option<f64>,
    pub permission_mode: String,
    pub expanded_lines: HashSet<usize>,
    pub prompt_history: HashMap<String, Vec<String>>,
    pub drafts: HashMap<String, String>,
    pub history_index: Option<usize>,
    pub history_draft: String,
    pub sidebar_scroll: f32,
    pub mention_open: bool,
    pub mention_selected: usize,
    pub mention_files: Vec<String>,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_selected: usize,
    pub help_open: bool,
    pub help_scroll: usize,
    pub inspect_mode: bool,
    pub context_menu: ContextMenu,
    state_dir: PathBuf,
}

impl GuiState {
    pub fn with_model(state: State, state_dir: &Path, model: &str, context_cap: usize) -> Self {
        let mut transcripts = HashMap::new();
        let mut history_tokens = HashMap::new();
        for agent in &state.agents {
            let history = agent_history(state_dir, agent);
            history_tokens.insert(agent.id.clone(), context_tokens_with_ratio(&history, agent.token_ratio));
            transcripts.insert(agent.id.clone(), messages_to_lines(&history));
        }
        let collapsed: HashSet<String> = state.ui.collapsed.iter().cloned().collect();
        let rows = tree_rows(&state, &collapsed);
        let saved_selected = state.ui.selected_agent.clone();
        let selected = saved_selected.as_deref()
            .and_then(|id| rows.iter().position(|r| matches!(r, TreeRow::Agent { agent, .. } if agent.id == id)))
            .or_else(|| rows.iter().position(|r| matches!(r, TreeRow::Agent { .. })))
            .unwrap_or(0);
        let theme_mode = ThemeMode::parse(&state.ui.theme).unwrap_or_default();
        let font_size = clamp_font_size(state.ui.font_size.unwrap_or(FONT_DEFAULT));
        let sidebar_width = clamp_sidebar_width(state.ui.sidebar_width.unwrap_or(SIDEBAR_WIDTH));
        let sidebar_scroll = state.ui.sidebar_scroll;
        let initial = rows.get(selected).and_then(|r| match r {
            TreeRow::Agent { agent, .. } => transcripts.get(&agent.id).map(Vec::as_slice),
            _ => None,
        }).unwrap_or(&[]);
        let transcript_list = new_list(initial.len());
        follow_list(&transcript_list);
        let transcript_sync = TranscriptSync::new(initial, font_size);
        Self {
            state,
            transcripts,
            history_tokens,
            phases: HashMap::new(),
            rows,
            collapsed,
            selected,
            focus: Focus::Sidebar,
            input: String::new(),
            answer_input: String::new(),
            prompt_dir: None,
            prompt_workspace: None,
            transcript_list,
            transcript_sync,
            transcript_follow: true,
            status_line: String::new(),
            queued: HashMap::new(),
            queued_prompts: HashMap::new(),
            prompt_spawn_child: None,
            model: model.to_string(),
            provider: crate::derive_provider(crate::DEFAULT_BASE_URL, None),
            context_cap,
            selection: None,
            search_open: false,
            search_query: String::new(),
            search_index: 0,
            slash_open: false,
            slash_selected: 0,
            history_open: false,
            history_sessions: Vec::new(),
            history_selected: 0,
            history_query: String::new(),
            history_search: false,
            history_rename: None,
            prompt_rename: None,
            prompt_ws_rename: None,
            confirm_workspace_remove: None,
            prompt_worktree: false,
            prompt_acceptance_cmd: None,
            prompt_land: None,
            spinner_tick: 0,
            pricing: HashMap::new(),
            theme_mode,
            font_size,
            sidebar_width,
            model_picker_open: false,
            model_picker_query: String::new(),
            model_picker_selected: 0,
            model_choices: Vec::new(),
            max_cost_usd: None,
            permission_mode: "yolo".into(),
            expanded_lines: HashSet::new(),
            prompt_history: HashMap::new(),
            drafts: HashMap::new(),
            history_index: None,
            history_draft: String::new(),
            sidebar_scroll,
            mention_open: false,
            mention_selected: 0,
            mention_files: Vec::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            help_open: false,
            help_scroll: 0,
            inspect_mode: false,
            context_menu: ContextMenu::default(),
            state_dir: state_dir.to_path_buf(),
        }
    }

    pub fn sync_queued(&mut self, counts: HashMap<String, usize>) {
        self.queued = counts;
    }

    pub fn has_working(&self) -> bool {
        self.state.agents.iter().any(|a| a.status == "working")
    }

    pub fn advance_spinner(&mut self) -> bool {
        let working = self.has_working();
        self.spinner_tick = if working { self.spinner_tick.wrapping_add(1) } else { 0 };
        working
    }

    pub fn rebuild_rows(&mut self) {
        let keep = self.selected_agent().map(|a| a.id.clone());
        let keep_ws = self.rows.get(self.selected).and_then(|r| match r {
            TreeRow::Workspace { workspace, .. } => Some(workspace.id.clone()),
            TreeRow::Agent { agent, .. } => Some(agent.workspace.clone()),
            TreeRow::Gap => None,
        });
        self.rows = tree_rows(&self.state, &self.collapsed);
        if let Some(id) = keep {
            if !self.select_agent(&id) {
                if let Some(ws) = keep_ws {
                    self.selected = self.rows.iter().position(|r| matches!(r,
                        TreeRow::Workspace { workspace, .. } if workspace.id == ws)).unwrap_or(0);
                }
            }
        } else if let Some(ws) = keep_ws {
            self.selected = self.rows.iter().position(|r| matches!(r,
                TreeRow::Workspace { workspace, .. } if workspace.id == ws)).unwrap_or(0);
        }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.follow_output();
        self.sync_ui_prefs();
    }

    pub fn refresh_state(&mut self, state: State) {
        self.state = state;
        for agent in &self.state.agents {
            if !self.transcripts.contains_key(&agent.id) {
                let history = agent_history(&self.state_dir, agent);
                self.history_tokens.insert(agent.id.clone(), context_tokens_with_ratio(&history, agent.token_ratio));
                self.transcripts.insert(agent.id.clone(), messages_to_lines(&history));
            }
        }
        self.rebuild_rows();
    }

    pub fn toggle_collapse(&mut self, workspace_id: &str) {
        if !self.collapsed.remove(workspace_id) {
            self.collapsed.insert(workspace_id.to_string());
        }
        self.rebuild_rows();
    }

    pub fn collapse_workspace(&mut self, workspace_id: &str) {
        self.collapsed.insert(workspace_id.to_string());
        self.rebuild_rows();
    }

    pub fn expand_workspace(&mut self, workspace_id: &str) {
        self.collapsed.remove(workspace_id);
        self.rebuild_rows();
    }

    pub fn restore_prefs(&mut self) {
        let collapsed: HashSet<String> = self.state.ui.collapsed.iter().cloned().collect();
        if collapsed != self.collapsed {
            self.collapsed = collapsed;
            self.rebuild_rows();
        }
        self.set_sidebar_scroll(self.state.ui.sidebar_scroll);
        if let Some(id) = self.state.ui.selected_agent.clone() {
            if self.selected_agent().map(|a| a.id.clone()).as_deref() != Some(id.as_str()) {
                self.select_agent(&id);
            }
        }
    }

    pub fn selected_workspace(&self) -> Option<String> {
        match self.rows.get(self.selected) {
            Some(TreeRow::Workspace { workspace, .. }) => Some(workspace.id.clone()),
            Some(TreeRow::Agent { agent, .. }) => Some(agent.workspace.clone()),
            _ => None,
        }
    }

    pub fn select_agent(&mut self, agent_id: &str) -> bool {
        let old = self.selected_agent().map(|a| a.id.clone());
        let found = self.rows.iter().position(|r| match r {
            TreeRow::Agent { agent, .. } => agent.id == agent_id,
            _ => false,
        });
        if let Some(i) = found {
            self.selected = i;
            self.switch_selected_agent(old);
            self.follow_output();
            self.sync_ui_prefs();
        }
        found.is_some()
    }

    pub fn remove_from_view(&mut self, agent_id: &str) {
        remove::remove_from_view(self, agent_id);
    }

    pub fn selected_agent(&self) -> Option<&Agent> {
        match self.rows.get(self.selected) {
            Some(TreeRow::Agent { agent, .. }) => Some(agent),
            _ => None,
        }
    }

    pub fn in_input(&self) -> bool {
        self.focus == Focus::Input
    }

    pub fn effective_model(&self) -> String {
        match self.selected_agent() {
            Some(agent) => crate::profiles::agent_model(agent, &self.model),
            None => self.model.clone(),
        }
    }

    pub fn effective_provider(&self) -> &str {
        let model = self.effective_model();
        self.model_choices.iter().find(|c| c.model == model)
            .map(|c| c.provider.as_str())
            .unwrap_or(&self.provider)
    }

    pub fn session_cost(&self, agent: Option<&crate::Agent>) -> f64 {
        let Some(agent) = agent else { return 0.0 };
        if agent.reported_cost > 0.0 {
            return agent.reported_cost;
        }
        let model = crate::profiles::agent_model(agent, &self.model);
        crate::pricing::estimate_cost(self.pricing.get(&model), agent.prompt_tokens, agent.completion_tokens, agent.cached_tokens)
            .unwrap_or(0.0)
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let old = self.selected_agent().map(|a| a.id.clone());
        let mut next = (self.selected as isize).saturating_add(delta).clamp(0, self.rows.len() as isize - 1);
        while matches!(self.rows.get(next as usize), Some(TreeRow::Gap)) {
            let step = if delta < 0 { -1 } else { 1 };
            let candidate = next + step;
            if candidate < 0 || candidate >= self.rows.len() as isize {
                break;
            }
            next = candidate;
        }
        self.selected = next as usize;
        self.switch_selected_agent(old);
        self.follow_output();
        self.sync_ui_prefs();
    }

    pub fn sync_transcript_list(&mut self) {
        let font_size = self.font_size;
        let active = self.selected_agent().map(|a| a.id.clone());
        let lines = active.and_then(|id| self.transcripts.get(&id)).map(Vec::as_slice).unwrap_or(&[]);
        let sync = &mut self.transcript_sync;
        let list = &self.transcript_list;
        sync.sync(lines, list, font_size);
    }

    pub fn replace_transcript_list(&mut self) {
        let active = self.selected_agent().map(|a| a.id.clone());
        let lines = active.and_then(|id| self.transcripts.get(&id)).map(Vec::as_slice).unwrap_or(&[]);
        let sync = &mut self.transcript_sync;
        let list = &self.transcript_list;
        sync.replace(lines, list);
    }

    pub fn follow_output(&mut self) {
        self.transcript_follow = true;
        follow_list(&self.transcript_list);
    }

    pub fn pin_output(&mut self) {
        self.transcript_follow = false;
        self.transcript_list.pause_following_tail();
    }

    pub fn user_scroll_output(&mut self, delta_px: f32) {
        let was_following = self.transcript_follow;
        let list = self.transcript_list.clone();
        list.set_follow_mode(if was_following {
            gpui::FollowMode::Tail
        } else {
            gpui::FollowMode::Normal
        });
        let _ = scroll_by_user_keeps_follow(&list, delta_px);
        self.transcript_follow = was_following && delta_px < 0.0 && scroll_max_pixels(&list) <= 0.0;
        self.transcript_list = list;
    }

    pub fn reveal_transcript_item(&mut self, ix: usize) {
        scroll_to_item(&self.transcript_list, ix);
        self.transcript_follow = false;
    }

    pub fn is_following_output(&self) -> bool {
        self.transcript_follow
    }

    pub fn context_usage(&self) -> (usize, usize) {
        let tokens = self.selected_agent()
            .and_then(|a| self.history_tokens.get(&a.id).copied())
            .unwrap_or(0);
        (tokens, self.context_cap)
    }

    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Focus::Sidebar => Focus::Input,
            Focus::Input => Focus::Sidebar,
        };
        self.refresh_slash();
    }

    pub fn start_new_workspace(&mut self, default_dir: &Path) {
        self.prompt_dir = Some(default_dir.display().to_string());
        self.input = default_dir.display().to_string();
        self.focus = Focus::Input;
        self.status_line = "new workspace: enter directory path".into();
    }

    pub fn cancel_input(&mut self) {
        self.close_slash();
        self.close_mention();
        self.prompt_dir = None;
        self.prompt_workspace = None;
        self.prompt_spawn_child = None;
        self.prompt_rename = None;
        self.prompt_ws_rename = None;
        self.confirm_workspace_remove = None;
        self.prompt_worktree = false;
        self.prompt_acceptance_cmd = None;
        self.prompt_land = None;
        self.input.clear();
        self.status_line.clear();
        self.focus = Focus::Sidebar;
    }

    pub fn start_workspace_prompt(&mut self) -> Action {
        let Some(ws_id) = self.selected_workspace() else { return Action::Redraw };
        let prompt = self.state.workspaces.iter()
            .find(|w| w.id == ws_id).and_then(|w| w.system_prompt.clone()).unwrap_or_default();
        self.prompt_workspace = Some(ws_id);
        self.input = prompt;
        self.focus = Focus::Input;
        self.status_line = "workspace system prompt: enter text (empty clears)".into();
        Action::Redraw
    }

    pub fn active_lines(&self) -> Option<&[TranscriptLine]> {
        self.selected_agent()
            .and_then(|a| self.transcripts.get(&a.id))
            .map(Vec::as_slice)
    }

    pub fn transcript_lines(&self) -> Vec<TranscriptLine> {
        self.active_lines().unwrap_or(&[]).to_vec()
    }

    pub fn transcript_len(&self) -> usize {
        self.selected_agent()
            .and_then(|a| self.transcripts.get(&a.id))
            .map(|lines| lines.len())
            .unwrap_or(0)
    }

    pub fn click_target(&mut self, target: ClickTarget) -> Action {
        click::click_target(self, target)
    }

    pub fn handle_key(&mut self, input: KeyInput) -> Action {
        keys::handle_key(self, input)
    }
}
