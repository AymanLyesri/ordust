mod actions;
mod render;

use super::model::{
    hit_test_slash, notification_target, send_notification, shorten, wheel_scroll_lines,
    Action, Focus, GuiState, KeyInput, ModelChoice, LayoutGeometry, NotificationTracker,
    ARROW_WIDTH, HEADER_HEIGHT, ROW_HEIGHT, SIDEBAR_WIDTH, STATUS_HEIGHT, TRANSCRIPT_LINE_HEIGHT,
};
use super::theme::Theme;
use crate::{Config, Engine, EngineEvent, State};
use gpui::{
    point, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle,
    Focusable, KeyDownEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, MouseButton,
    ScrollDelta, ScrollEvent, ScrollHandle, Subscription, Window,
};
use gpui_component::input::{InputEvent, TextareaState};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

pub(super) const CARD_HEADER_HEIGHT: f32 = 40.0;
pub(super) const CARD_MARGIN: f32 = 10.0;

pub struct GuiView {
    pub model: GuiState,
    pub(super) theme: Theme,
    engine: Arc<Engine>,
    rx: Arc<Mutex<mpsc::Receiver<(String, EngineEvent)>>>,
    focus_handle: FocusHandle,
    input_state: Entity<TextareaState>,
    transcript_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    sidebar_scroll_restored: bool,
    geometry: LayoutGeometry,
    dragging: bool,
    transcript_click: bool,
    separator_click: bool,
    resizing_sidebar: Option<f32>,
    picker_tx: mpsc::Sender<PathBuf>,
    picker_rx: Arc<Mutex<mpsc::Receiver<PathBuf>>>,
    pending_picks: Vec<PathBuf>,
    notifier: NotificationTracker,
    notified_state: State,
    pending_focus: Option<String>,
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
        let input_state = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(1, 4).submit_on_enter(true).placeholder("Ask the selected agent…")
        });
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
        let (picker_tx, picker_rx) = mpsc::channel();
        let picker_rx = Arc::new(Mutex::new(picker_rx));
        let mut model = GuiState::with_model(state.clone(), state_dir, &config.model, config.context_cap);
        let primary_provider = crate::derive_provider(&config.base_url, config.provider.as_deref());
        model.provider = primary_provider.clone();
        model.pricing = config.pricing.clone();
        let mut choices = vec![ModelChoice { provider: primary_provider, model: config.model.clone(), primary: true }];
        for fallback in &config.fallback_models {
            choices.push(ModelChoice {
                provider: crate::derive_provider(&fallback.base_url, fallback.provider.as_deref()),
                model: fallback.model.clone(),
                primary: false,
            });
        }
        model.set_model_choices(choices);
        model.max_cost_usd = config.max_cost_usd;
        model.permission_mode = config.permission_mode.as_str().to_string();
        let theme = model.theme();
        let view = Self {
            model,
            theme,
            engine,
            rx,
            focus_handle: cx.focus_handle(),
            input_state,
            transcript_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            sidebar_scroll_restored: false,
            geometry: LayoutGeometry {
                sidebar_width: SIDEBAR_WIDTH,
                header_height: HEADER_HEIGHT,
                row_height: ROW_HEIGHT,
                arrow_width: ARROW_WIDTH,
                row_count: 0,
                input_top: 0.0,
                footer_top: 0.0,
            },
            dragging: false,
            transcript_click: false,
            separator_click: false,
            resizing_sidebar: None,
            picker_tx,
            picker_rx,
            pending_picks: Vec::new(),
            notifier: NotificationTracker::new(config.notifications),
            notified_state: state,
            pending_focus: None,
            _input_subscription: input_subscription,
        };
        let rx = Arc::clone(&view.rx);
        let picker_rx = Arc::clone(&view.picker_rx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                let pending: Vec<_> = {
                    let guard = rx.lock().unwrap();
                    guard.try_iter().collect()
                };
                let picked: Vec<_> = {
                    let guard = picker_rx.lock().unwrap();
                    guard.try_iter().collect()
                };
                if pending.is_empty() && picked.is_empty() {
                    continue;
                }
                let update = this.update(cx, |view, cx| {
                    if !pending.is_empty() {
                        view.drain_events(pending, cx);
                    }
                    if !picked.is_empty() {
                        view.pending_picks.extend(picked);
                        cx.notify();
                    }
                });
                if update.is_err() {
                    break;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            loop {
                let working = this.update(cx, |view, cx| {
                    view.notify_transitions(cx);
                    let working = view.model.advance_spinner();
                    if working {
                        cx.notify();
                    }
                    working
                }).unwrap_or(false);
                cx.background_executor().timer(if working {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(1)
                }).await;
            }
        }).detach();
        view
    }

    fn notify_transitions(&mut self, cx: &mut Context<Self>) {
        for note in self.notifier.decide(&self.notified_state, &self.model.state) {
            if let Some(id) = notification_target(&note, &self.model.state) {
                self.pending_focus = Some(id);
                cx.notify();
            }
            std::thread::spawn(move || {
                let _ = send_notification(&note, None);
            });
        }
        self.notified_state = self.model.state.clone();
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
        self.model.sync_queued_prompts(self.engine.queued_prompts());
        self.apply_scroll_offset();
        self.notify_transitions(cx);
        cx.notify();
    }

    fn sync_input_state(&self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input_state.clone();
        let value = value.to_string();
        let placeholder = if self.model.model_picker_open {
            "Search models…".into()
        } else if self.model.history_rename.is_some() {
            "Rename session…".into()
        } else if self.model.confirm_workspace_remove.is_some() {
            self.model.workspace_remove_prompt().unwrap_or_default()
        } else if self.model.prompt_ws_rename.is_some() {
            "Rename workspace…".into()
        } else if self.model.prompt_spawn_child.is_some() {
            "Child agent name…".into()
        } else if self.model.prompt_worktree {
            "<repo-path> <branch>…".into()
        } else if self.model.prompt_acceptance_cmd.is_some() {
            "acceptance command (empty clears)…".into()
        } else if self.model.prompt_land.is_some() {
            "land commit message…".into()
        } else if self.model.prompt_workspace.is_some() {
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
        if input.key == "enter" && input.shift && self.model.in_input()
            && self.model.free_input() && !self.model.slash_popover_visible()
            && !self.model.mention_popover_visible()
        {
            return;
        }
        let modal = self.model.search_open || self.model.history_open || self.model.model_picker_open
            || self.model.prompt_rename.is_some() || self.model.prompt_ws_rename.is_some()
            || self.model.prompt_worktree || self.model.confirm_workspace_remove.is_some()
            || self.model.prompt_acceptance_cmd.is_some() || self.model.prompt_land.is_some()
            || self.model.prompt_spawn_child.is_some();
        let slash = self.model.slash_popover_visible();
        let mention = self.model.mention_popover_visible();
        let history_nav = self.model.in_input() && !modal && !slash && !mention
            && !input.shift && !input.alt
            && matches!(input.key.as_str(), "up" | "down")
            && (input.control || !self.model.input.contains('\n'));
        let special = modal
            || (slash && matches!(input.key.as_str(), "up" | "down" | "tab" | "escape" | "enter"))
            || (mention && matches!(input.key.as_str(), "up" | "down" | "tab" | "escape" | "enter"))
            || history_nav
            || (self.model.confirm_workspace_remove.is_some() && matches!(input.key.as_str(), "y" | "Y" | "n" | "N"))
            || (input.control && matches!(input.key.as_str(), "f" | "n" | "c" | "d" | "=" | "+" | "-" | "0"))
            || (self.model.model_picker_open && !input.control && !input.alt)
            || matches!(input.key.as_str(), "tab" | "escape" | "enter" | "pageup" | "pagedown");
        let sidebar_key = !modal && !self.model.in_input()
            && matches!(input.key.as_str(), "up" | "down" | "left" | "right" | "j" | "k" | "q" | "w" | "x" | "s" | "c" | "h" | "e" | "r" | "m" | "X" | "g" | "o" | "A" | "v" | "l" | "t" | "n" | "S" | "/");
        if !special && !sidebar_key {
            return;
        }
        window.prevent_default();
        let key_name = input.key.clone();
        let action = self.model.handle_key(input);
        if matches!(action, Action::Submit { .. } | Action::Reply { .. } | Action::NewWorkspace { .. }
            | Action::Cancel { .. } | Action::CancelSubtree { .. } | Action::SpawnChild { .. }
            | Action::Remove { .. } | Action::Approve { .. }
            | Action::SetWorkspacePrompt { .. } | Action::Compact { .. }
            | Action::PickFolder | Action::RenameWorkspace { .. } | Action::RemoveWorkspace { .. }
            | Action::WorktreeWorkspace { .. } | Action::OpenEditor { .. }
            | Action::SetAcceptanceCmd { .. } | Action::VerifyWorkspace { .. } | Action::LandWorkspace { .. }
            | Action::DeleteSession { .. } | Action::RenameSession { .. } | Action::ExportSession { .. }
            | Action::SetTheme { .. } | Action::SetFont { .. })
            || action == Action::Quit {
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

    fn transcript_viewport_lines(&self, window: &Window) -> usize {
        let available = window.bounds().size.height.as_f32()
            - CARD_MARGIN * 2.0 - CARD_HEADER_HEIGHT - self.model.input_row_height() - STATUS_HEIGHT - 40.0;
        ((available / TRANSCRIPT_LINE_HEIGHT).ceil() as usize).max(1)
    }

    fn visible_line_at(&self, y: f32, window: &Window) -> Option<usize> {
        self.model.visible_line_at_y(
            self.transcript_y(y),
            TRANSCRIPT_LINE_HEIGHT,
            self.transcript_viewport_lines(window),
        )
    }

    fn on_transcript_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.dragging = true;
            self.transcript_click = true;
            if let Some(line) = self.visible_line_at(event.position.y.as_f32(), window) {
                self.model.start_selection(line);
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    fn on_transcript_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && event.dragging() {
            if let Some(line) = self.visible_line_at(event.position.y.as_f32(), window) {
                self.model.extend_selection(line);
                cx.notify();
            }
        }
    }

    fn on_transcript_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        cx.stop_propagation();
    }

    pub(super) fn swallow_mouse_down(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
    }

    fn on_drop_paths(&mut self, paths: &gpui::ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let actions = self.model.drop_paths(paths.paths());
        if actions.is_empty() {
            self.sync_input_state(&self.model.input, window, cx);
            cx.notify();
            return;
        }
        for action in actions {
            self.perform(action, window, cx);
        }
    }

    pub(super) fn sync_sidebar_scroll(&mut self) {
        if !self.sidebar_scroll_restored {
            let y = self.model.sidebar_scroll;
            self.sidebar_scroll.set_offset(point(px(0.0), px(-y)));
            self.sidebar_scroll_restored = true;
            return;
        }
        let y = -self.sidebar_scroll.offset().y.as_f32();
        let previous = self.model.sidebar_scroll;
        self.model.set_sidebar_scroll(y);
        if (self.model.sidebar_scroll - previous).abs() > 0.01 {
            self.persist_ui();
        }
    }

    fn on_separator_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.resizing_sidebar = Some(self.model.sidebar_width - event.position.x.as_f32());
            self.separator_click = true;
        }
        cx.stop_propagation();
    }

    fn on_root_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(offset) = self.resizing_sidebar {
            if event.dragging() {
                let width = self.model.set_sidebar_width(event.position.x.as_f32() - offset);
                self.geometry.sidebar_width = width;
                cx.notify();
            }
        }
    }

    fn on_root_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.resizing_sidebar.take().is_some() {
            self.perform(Action::SaveUi, _window, cx);
        }
    }

    fn on_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.transcript_click {
            self.transcript_click = false;
            return;
        }
        if self.separator_click {
            self.separator_click = false;
            return;
        }
        let pos = event.position();
        if let Some(row) = self.model.mention_row_at(pos.x.as_f32(), pos.y.as_f32(), &self.geometry) {
            let action = self.model.click_mention(row);
            self.perform(action, window, cx);
            return;
        }
        let slash_count = if self.model.slash_popover_visible() {
            self.model.slash_items().len()
        } else {
            0
        };
        let target = hit_test_slash(pos.x.as_f32(), pos.y.as_f32(), &self.geometry, &self.model.rows, slash_count);
        if self.model.model_picker_open {
            self.model.close_model_picker();
            if matches!(target, crate::gui::model::ClickTarget::Content | crate::gui::model::ClickTarget::None) {
                cx.notify();
                return;
            }
        }
        let action = self.model.click_target(target);
        self.perform(action, window, cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => p.y.as_f32(),
            ScrollDelta::Lines(p) => p.y * 20.0,
        };
        let lines = wheel_scroll_lines(dy);
        if lines != 0 {
            self.model.scroll_transcript(lines);
            self.apply_scroll_offset();
            cx.notify();
        }
    }
}
