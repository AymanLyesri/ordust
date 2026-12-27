mod render;

use super::model::{
    hit_test, shorten, Action, Focus, GuiState, KeyInput, LayoutGeometry, ARROW_WIDTH, HEADER_HEIGHT,
    INPUT_HEIGHT, ROW_HEIGHT, SIDEBAR_WIDTH, STATUS_HEIGHT,
};
use crate::{create_workspace, Config, Engine, EngineEvent, State};
use gpui::{
    point, prelude::*, px, rgb, App, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, KeyDownEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, MouseButton,
    ScrollDelta, ScrollEvent, ScrollHandle, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

pub(super) const BG: u32 = 0x0d0f12;
pub(super) const SIDEBAR_BG: u32 = 0x111317;
pub(super) const CARD_BG: u32 = 0x15181d;
pub(super) const CARD_HEADER_HEIGHT: f32 = 40.0;
pub(super) const CARD_MARGIN: f32 = 10.0;
pub(super) const BORDER: u32 = 0x272c34;
pub(super) const FG: u32 = 0xe6e8eb;
pub(super) const MUTED: u32 = 0x8b929c;
pub(super) const SELECTED: u32 = 0x252b35;
pub(super) const WORKING: u32 = 0xe5a93c;
pub(super) const DONE: u32 = 0x4ec98b;
pub(super) const ERROR: u32 = 0xf06a6a;
pub(super) const ACCENT: u32 = 0x6ea8fe;
pub(super) const USER_BG: u32 = 0x1b2028;
pub(super) const TOOL_BG: u32 = 0x181c23;

pub(super) fn color(hex: u32) -> gpui::Hsla {
    rgb(hex).into()
}

pub(super) fn status_color(status: &str) -> gpui::Hsla {
    match status {
        "working" => color(ACCENT),
        "done" => color(DONE),
        "error" => color(ERROR),
        "blocked" => color(WORKING),
        _ => color(MUTED),
    }
}

pub struct GuiView {
    pub model: GuiState,
    engine: Arc<Engine>,
    rx: Arc<Mutex<mpsc::Receiver<(String, EngineEvent)>>>,
    focus_handle: FocusHandle,
    input_state: Entity<InputState>,
    transcript_scroll: ScrollHandle,
    geometry: LayoutGeometry,
    state_dir: PathBuf,
    dragging: bool,
    transcript_click: bool,
    _input_subscription: Subscription,
}

impl Focusable for GuiView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GuiView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        config: &Config,
        state_dir: &PathBuf,
        state: State,
        engine: Arc<Engine>,
        rx: Arc<Mutex<mpsc::Receiver<(String, EngineEvent)>>>,
    ) -> Self {
        let input_state = cx.new(|cx| InputState::new(window, cx).placeholder("Ask the selected agent…"));
        let input_subscription = cx.subscribe(&input_state, |this, entity, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => {
                    let value = entity.read(cx).value().to_string();
                    this.model.set_input(value);
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.model.focus = Focus::Input;
                    cx.notify();
                }
                _ => {}
            }
        });
        let view = Self {
            model: GuiState::with_model(state, state_dir, &config.model, config.context_cap),
            engine,
            rx,
            focus_handle: cx.focus_handle(),
            input_state,
            transcript_scroll: ScrollHandle::new(),
            geometry: LayoutGeometry {
                sidebar_width: SIDEBAR_WIDTH,
                header_height: HEADER_HEIGHT,
                row_height: ROW_HEIGHT,
                arrow_width: ARROW_WIDTH,
                row_count: 0,
                input_top: 0.0,
                footer_top: 0.0,
            },
            state_dir: state_dir.clone(),
            dragging: false,
            transcript_click: false,
            _input_subscription: input_subscription,
        };
        let rx = Arc::clone(&view.rx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                let pending: Vec<_> = {
                    let guard = rx.lock().unwrap();
                    guard.try_iter().collect()
                };
                if pending.is_empty() {
                    continue;
                }
                if this.update(cx, |view, cx| view.drain_events(pending, cx)).is_err() {
                    break;
                }
            }
        }).detach();
        view
    }

    fn drain_events(&mut self, pending: Vec<(String, EngineEvent)>, cx: &mut Context<Self>) {
        let compacted: Vec<String> = pending.iter()
            .filter(|(_, ev)| matches!(ev, EngineEvent::Notice(_)))
            .map(|(id, _)| id.clone())
            .collect();
        for (id, ev) in pending {
            self.model.apply_event(&id, &ev);
        }
        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
        for id in compacted {
            self.model.reload_tokens(&id);
        }
        self.model.sync_queued(self.engine.queued_counts());
        self.apply_scroll_offset();
        cx.notify();
    }

    fn sync_input_state(&self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input_state.clone();
        let value = value.to_string();
        let placeholder = if self.model.prompt_workspace.is_some() {
            "workspace system prompt (empty clears)…".into()
        } else if self.model.prompt_dir.is_some() {
            "Directory path…".into()
        } else if self.model.prompt_rename.is_some() {
            "Rename agent…".into()
        } else if self.model.search_open {
            "Search…".into()
        } else if self.model.selected_agent().is_some_and(|a| a.pending_approval.is_some()) {
            "y / n to approve…".into()
        } else if let Some(question) = self.model.selected_agent().and_then(|a| a.pending_question.as_deref()) {
            format!("answer: {}", shorten(&question.replace(['\r', '\n'], " "), 60))
        } else {
            "Ask the selected agent…".into()
        };
        input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_value(value, window, cx);
        });
    }

    fn sync_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.in_input() {
            let input = self.input_state.clone();
            input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    fn apply_scroll_offset(&self) {
        if self.model.auto_follow {
            self.transcript_scroll.scroll_to_bottom();
            return;
        }
        let max_y = self.transcript_scroll.max_offset().y;
        let lines = self.model.scroll as f32 * 18.0;
        let y = (-px(lines)).max(-max_y).min(px(0.0));
        self.transcript_scroll.set_offset(point(px(0.0), y));
    }

    fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::None | Action::Redraw => {}
            Action::Quit => cx.quit(),
            Action::Submit { agent_id, prompt } => {
                let status = match self.engine.submit(&agent_id, &prompt) {
                    Ok(true) => format!("submitted to {}", self.model.state.agents.iter()
                        .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                    Ok(false) => "prompt queued until current turn ends".into(),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::Reply { agent_id, text } => {
                let status = match self.engine.reply(&agent_id, &text) {
                    Ok(_) => format!("replied to {}", self.model.state.agents.iter()
                        .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::NewWorkspace { path } => {
                let mut state = self.engine.rt.state.lock().unwrap();
                let status = match create_workspace(&self.state_dir, &mut state, &path) {
                    Ok(agent) => {
                        let name = agent.name.clone();
                        let id = agent.id.clone();
                        self.model.refresh_state(state.clone());
                        self.model.collapsed.remove(&agent.workspace);
                        self.model.rebuild_rows();
                        self.model.select_agent(&id);
                        format!("created workspace {}", name)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
            Action::Approve { agent_id, allow } => {
                let result = self.engine.approve(&agent_id, allow);
                self.model.status_line = match &result {
                    Ok(_) => if allow { "approved".into() } else { "denied by user".into() },
                    Err(e) => e.clone(),
                };
                if result.is_ok() {
                    self.model.input.clear();
                    let state = self.engine.rt.state.lock().unwrap().clone();
                    self.model.refresh_state(state);
                }
                self.sync_input_state("", window, cx);
            }
            Action::SetWorkspacePrompt { workspace_id, prompt } => {
                self.model.set_workspace_prompt(&workspace_id, &prompt);
                self.model.status_line = if prompt.trim().is_empty() {
                    "cleared workspace system prompt".into()
                } else {
                    "updated workspace system prompt".into()
                };
                self.sync_input_state("", window, cx);
            }
            Action::Compact { agent_id } => {
                let status = match self.engine.compact(&agent_id) {
                    Ok(true) => "compacted history".into(),
                    Ok(false) => "nothing to compact".into(),
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                self.model.reload_tokens(&agent_id);
            }
            Action::Copy => {
                let text = self.model.copied_text();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.model.status_line = if self.model.selection.is_some() {
                    "copied selected lines".into()
                } else {
                    "copied last assistant message".into()
                };
            }
            Action::NewSession { agent_id } => {
                let result = self.engine.new_session(&agent_id);
                self.model.status_line = match result {
                    Ok(archive) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.reload_transcript(&agent_id);
                        if archive.is_empty() {
                            "started new session".into()
                        } else {
                            format!("started new session (archived {})", archive)
                        }
                    }
                    Err(e) => e,
                };
            }
            Action::OpenHistory { agent_id } => {
                self.model.status_line = match self.engine.list_sessions(&agent_id) {
                    Ok(sessions) => {
                        if self.model.open_history(sessions) {
                            "sessions: Up/Down select, Enter load, Esc close".into()
                        } else {
                            "no sessions found".into()
                        }
                    }
                    Err(e) => e,
                };
            }
            Action::UseSession { agent_id, file } => {
                self.model.status_line = match self.engine.use_session(&agent_id, &file) {
                    Ok(()) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        self.model.reload_transcript(&agent_id);
                        format!("loaded session {}", file)
                    }
                    Err(e) => e,
                };
            }
            Action::Rename { agent_id, name } => {
                self.model.status_line = match self.engine.rename(&agent_id, &name) {
                    Ok(()) => {
                        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                        format!("renamed agent to {}", name)
                    }
                    Err(e) => e,
                };
            }
            Action::Export { agent_id } => {
                self.model.status_line = match self.engine.export_markdown(&agent_id) {
                    Ok(path) => {
                        let notice = format!("exported {}", path.display());
                        self.model.apply_event(&agent_id, &crate::EngineEvent::Notice(notice.clone()));
                        notice
                    }
                    Err(e) => e,
                };
            }
            Action::Cancel { agent_id } => {
                self.model.status_line = match self.engine.cancel(&agent_id) {
                    Ok(true) => "cancelled turn".into(),
                    Ok(false) => "no active turn to cancel".into(),
                    Err(e) => e,
                };
            }
            Action::Remove { agent_id } => {
                let name = self.model.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.clone()).unwrap_or_else(|| agent_id.clone());
                self.model.status_line = match self.engine.remove(&agent_id) {
                    Ok(()) => {
                        self.model.remove_from_view(&agent_id);
                        self.model.sync_queued(self.engine.queued_counts());
                        format!("removed agent {}", name)
                    }
                    Err(e) => e,
                };
            }
        }
        self.sync_input_state(&self.model.input, window, cx);
        self.apply_scroll_offset();
        self.sync_focus(window, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let input = KeyInput {
            key: k.key.clone(),
            control: k.modifiers.control,
            alt: k.modifiers.alt,
            shift: k.modifiers.shift,
        };
        if input.control && !input.alt && input.key == "c" {
            window.prevent_default();
            self.perform(Action::Copy, window, cx);
            return;
        }
        if input.control && !input.alt && input.key == "d" {
            window.prevent_default();
            self.perform(Action::Quit, window, cx);
            return;
        }
        let approving = self.model.selected_agent().is_some_and(|a| a.pending_approval.is_some())
            && self.model.prompt_dir.is_none()
            && self.model.prompt_workspace.is_none()
            && !input.control && !input.alt
            && matches!(input.key.as_str(), "y" | "n");
        if approving {
            window.prevent_default();
            let action = self.model.handle_key(input);
            self.perform(action, window, cx);
            return;
        }
        let modal = self.model.search_open || self.model.history_open || self.model.prompt_rename.is_some();
        let special = modal
            || (input.control && matches!(input.key.as_str(), "f" | "n" | "c" | "d"))
            || matches!(input.key.as_str(), "tab" | "escape" | "enter" | "pageup" | "pagedown");
        let sidebar_key = !modal && !self.model.in_input()
            && matches!(input.key.as_str(), "up" | "down" | "left" | "right" | "j" | "k" | "q" | "w" | "x" | "s" | "c" | "h" | "e" | "r" | "/");
        if !special && !sidebar_key {
            return;
        }
        window.prevent_default();
        let key_name = input.key.clone();
        let action = self.model.handle_key(input);
        if matches!(action, Action::Submit { .. } | Action::Reply { .. } | Action::NewWorkspace { .. }
            | Action::Cancel { .. } | Action::Remove { .. } | Action::Approve { .. }
            | Action::SetWorkspacePrompt { .. } | Action::Compact { .. }) || action == Action::Quit {
            self.perform(action, window, cx);
            return;
        }
        if matches!(key_name.as_str(), "pageup" | "pagedown")
            || action == Action::Redraw && self.model.auto_follow
        {
            self.apply_scroll_offset();
        }
        self.perform(action, window, cx);
    }

    fn transcript_y(&self, y: f32) -> f32 {
        y - (CARD_MARGIN + CARD_HEADER_HEIGHT + 12.0)
    }

    fn on_transcript_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.dragging = true;
            self.transcript_click = true;
            if let Some(line) = self.model.line_at_y(self.transcript_y(event.position.y.as_f32()), 22.0) {
                self.model.start_selection(line);
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    fn on_transcript_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && event.dragging() {
            if let Some(line) = self.model.line_at_y(self.transcript_y(event.position.y.as_f32()), 22.0) {
                self.model.extend_selection(line);
                cx.notify();
            }
        }
    }

    fn on_transcript_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        cx.stop_propagation();
    }

    fn on_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.transcript_click {
            self.transcript_click = false;
            return;
        }
        let pos = event.position();
        let target = hit_test(pos.x.as_f32(), pos.y.as_f32(), &self.geometry, &self.model.rows);
        let action = self.model.click_target(target);
        self.perform(action, window, cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => p.y.as_f32(),
            ScrollDelta::Lines(p) => p.y * 20.0,
        };
        let lines = (dy / 20.0).round() as isize;
        if lines != 0 {
            self.model.scroll_transcript(lines);
            self.apply_scroll_offset();
            cx.notify();
        }
    }
}
