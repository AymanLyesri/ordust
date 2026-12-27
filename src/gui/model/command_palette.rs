use super::{Action, Focus, GuiState};
use std::env;
use std::path::PathBuf;

pub const PALETTE_ROW_HEIGHT: f32 = 32.0;
pub const PALETTE_WIDTH: f32 = 560.0;
pub const HELP_WIDTH: f32 = 680.0;
pub const HELP_ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub keywords: &'static str,
}

pub const PALETTE_COMMANDS: &[PaletteCommand] = &[
    PaletteCommand { id: "focus-input", label: "Focus prompt input", hint: "Tab", keywords: "focus input prompt" },
    PaletteCommand { id: "focus-sidebar", label: "Focus sidebar", hint: "Tab", keywords: "focus sidebar tree" },
    PaletteCommand { id: "next-agent", label: "Next agent", hint: "Down / j", keywords: "navigation next select agent" },
    PaletteCommand { id: "prev-agent", label: "Previous agent", hint: "Up / k", keywords: "navigation previous select agent" },
    PaletteCommand { id: "collapse-workspace", label: "Collapse workspace", hint: "Left", keywords: "navigation collapse fold" },
    PaletteCommand { id: "expand-workspace", label: "Expand workspace", hint: "Right", keywords: "navigation expand unfold" },
    PaletteCommand { id: "new-workspace-picker", label: "New workspace (pick folder)", hint: "+", keywords: "workspace folder picker new" },
    PaletteCommand { id: "new-workspace-path", label: "New workspace (type path)", hint: "w", keywords: "workspace path directory new" },
    PaletteCommand { id: "rename-workspace", label: "Rename workspace", hint: "m", keywords: "workspace rename" },
    PaletteCommand { id: "remove-workspace", label: "Remove workspace", hint: "X", keywords: "workspace delete remove" },
    PaletteCommand { id: "worktree-workspace", label: "Create git worktree workspace", hint: "g", keywords: "workspace git worktree branch" },
    PaletteCommand { id: "open-editor", label: "Open workspace in editor", hint: "o", keywords: "workspace editor open" },
    PaletteCommand { id: "workspace-prompt", label: "Set workspace system prompt", hint: "s", keywords: "workspace system prompt" },
    PaletteCommand { id: "acceptance-cmd", label: "Set acceptance command", hint: "A", keywords: "workspace acceptance verify command" },
    PaletteCommand { id: "verify-workspace", label: "Verify workspace (cached)", hint: "v", keywords: "workspace verify acceptance" },
    PaletteCommand { id: "land-workspace", label: "Land workspace (verify + commit)", hint: "l", keywords: "workspace land commit git" },
    PaletteCommand { id: "new-session", label: "New session", hint: "/new · Ctrl+N", keywords: "session clear archive fresh" },
    PaletteCommand { id: "open-history", label: "Open session history", hint: "h", keywords: "session history load overlay" },
    PaletteCommand { id: "rename-agent", label: "Rename agent", hint: "r", keywords: "agent rename" },
    PaletteCommand { id: "export-markdown", label: "Export transcript to markdown", hint: "e", keywords: "agent export markdown" },
    PaletteCommand { id: "compact-history", label: "Compact conversation history", hint: "c", keywords: "agent compact context" },
    PaletteCommand { id: "remove-agent", label: "Remove agent and descendants", hint: "x", keywords: "agent delete remove" },
    PaletteCommand { id: "cancel-turn", label: "Cancel running turn", hint: "Esc", keywords: "agent cancel stop abort" },
    PaletteCommand { id: "model-picker", label: "Choose model", hint: "/model", keywords: "model picker provider fallback" },
    PaletteCommand { id: "search-transcript", label: "Search transcript", hint: "Ctrl+F", keywords: "search find transcript" },
    PaletteCommand { id: "copy-selection", label: "Copy selected transcript", hint: "Ctrl+C", keywords: "copy clipboard selection" },
    PaletteCommand { id: "toggle-theme", label: "Toggle dark/light theme", hint: "t", keywords: "theme dark light appearance" },
    PaletteCommand { id: "font-larger", label: "Increase font size", hint: "Ctrl+=", keywords: "font size larger" },
    PaletteCommand { id: "font-smaller", label: "Decrease font size", hint: "Ctrl+-", keywords: "font size smaller" },
    PaletteCommand { id: "font-reset", label: "Reset font size", hint: "Ctrl+0", keywords: "font size reset default" },
    PaletteCommand { id: "help", label: "Show keyboard shortcuts", hint: "? / F1", keywords: "help keybindings shortcuts overlay" },
    PaletteCommand { id: "quit", label: "Quit ordust", hint: "q / Ctrl+D", keywords: "quit exit close" },
];

impl GuiState {
    pub fn open_palette(&mut self) -> bool {
        self.close_slash();
        self.close_mention();
        self.close_model_picker();
        self.search_open = false;
        self.history_open = false;
        self.help_open = false;
        self.palette_open = true;
        self.palette_query.clear();
        self.palette_selected = 0;
        true
    }

    pub fn close_palette(&mut self) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_selected = 0;
    }

    pub fn open_help(&mut self) {
        self.close_palette();
        self.help_open = true;
        self.help_scroll = 0;
    }

    pub fn close_help(&mut self) {
        self.help_open = false;
        self.help_scroll = 0;
    }

    pub fn scroll_help(&mut self, delta: isize) {
        self.help_scroll = (self.help_scroll as isize + delta).clamp(0, 200) as usize;
    }

    pub fn palette_items(&self) -> Vec<&'static PaletteCommand> {
        let q = self.palette_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return PALETTE_COMMANDS.iter().collect();
        }
        PALETTE_COMMANDS.iter()
            .filter(|c| {
                c.label.to_ascii_lowercase().contains(&q)
                    || c.hint.to_ascii_lowercase().contains(&q)
                    || c.id.contains(&q)
                    || c.keywords.contains(&q)
            })
            .collect()
    }

    pub fn palette_move(&mut self, delta: isize) {
        let len = self.palette_items().len();
        if len == 0 {
            self.palette_selected = 0;
            return;
        }
        self.palette_selected = (self.palette_selected as isize + delta).rem_euclid(len as isize) as usize;
    }

    pub fn palette_push(&mut self, text: &str) {
        self.palette_query.push_str(text);
        self.palette_selected = 0;
    }

    pub fn palette_backspace(&mut self) {
        self.palette_query.pop();
        self.palette_selected = 0;
    }

    pub fn palette_execute_selected(&mut self) -> Action {
        let items = self.palette_items();
        if items.is_empty() {
            return Action::Redraw;
        }
        let idx = self.palette_selected.min(items.len() - 1);
        self.palette_execute(idx)
    }

    pub fn palette_execute(&mut self, index: usize) -> Action {
        let items = self.palette_items();
        let Some(cmd) = items.get(index).copied() else {
            return Action::Redraw;
        };
        self.palette_selected = index;
        self.close_palette();
        match cmd.id {
            "focus-input" => {
                self.focus = Focus::Input;
                self.refresh_slash();
                Action::Redraw
            }
            "focus-sidebar" => {
                self.focus = Focus::Sidebar;
                self.close_slash();
                Action::Redraw
            }
            "next-agent" => {
                self.move_selection(1);
                Action::Redraw
            }
            "prev-agent" => {
                self.move_selection(-1);
                Action::Redraw
            }
            "collapse-workspace" => {
                if let Some(ws) = self.selected_workspace() { self.collapse_workspace(&ws); }
                Action::Redraw
            }
            "expand-workspace" => {
                if let Some(ws) = self.selected_workspace() { self.expand_workspace(&ws); }
                Action::Redraw
            }
            "new-workspace-picker" => Action::PickFolder,
            "new-workspace-path" => {
                let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                self.start_new_workspace(&cwd);
                Action::Redraw
            }
            "rename-workspace" => self.start_workspace_rename(),
            "remove-workspace" => self.start_workspace_remove(),
            "worktree-workspace" => self.start_worktree(),
            "open-editor" => self.selected_workspace()
                .map(|workspace_id| Action::OpenEditor { workspace_id })
                .unwrap_or_else(|| { self.status_line = "no workspace selected".into(); Action::Redraw }),
            "workspace-prompt" => self.start_workspace_prompt(),
            "acceptance-cmd" => self.start_acceptance_cmd(),
            "verify-workspace" => self.selected_workspace()
                .map(|workspace_id| Action::VerifyWorkspace { workspace_id })
                .unwrap_or_else(|| { self.status_line = "no workspace selected".into(); Action::Redraw }),
            "land-workspace" => self.start_land(),
            "new-session" => self.selected_agent()
                .map(|a| Action::NewSession { agent_id: a.id.clone() })
                .unwrap_or_else(|| { self.status_line = "no agent selected".into(); Action::Redraw }),
            "open-history" => self.selected_agent()
                .map(|a| Action::OpenHistory { agent_id: a.id.clone() })
                .unwrap_or_else(|| { self.status_line = "no agent selected".into(); Action::Redraw }),
            "rename-agent" => self.start_rename(),
            "export-markdown" => self.selected_agent()
                .map(|a| Action::Export { agent_id: a.id.clone() })
                .unwrap_or_else(|| { self.status_line = "no agent selected".into(); Action::Redraw }),
            "compact-history" => self.selected_agent()
                .map(|a| Action::Compact { agent_id: a.id.clone() })
                .unwrap_or_else(|| { self.status_line = "no agent selected".into(); Action::Redraw }),
            "remove-agent" => self.selected_agent()
                .map(|a| Action::Remove { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "cancel-turn" => self.selected_agent()
                .map(|a| Action::Cancel { agent_id: a.id.clone() })
                .unwrap_or(Action::Redraw),
            "model-picker" => {
                if self.open_model_picker() {
                    Action::Redraw
                } else {
                    self.status_line = format!("model: {} (use /model <name>)", self.effective_model());
                    Action::Redraw
                }
            }
            "search-transcript" => {
                self.open_search();
                Action::Redraw
            }
            "copy-selection" => Action::Copy,
            "toggle-theme" => Action::SetTheme { raw: "toggle".into() },
            "font-larger" => Action::SetFont { raw: "+".into() },
            "font-smaller" => Action::SetFont { raw: "-".into() },
            "font-reset" => Action::SetFont { raw: "reset".into() },
            "help" => {
                self.open_help();
                Action::Redraw
            }
            "quit" => Action::Quit,
            _ => Action::Redraw,
        }
    }
}
