mod actions;
mod context_menu;
mod control;
mod input;
mod inspect;
mod reload;
mod render;
mod state;
mod transcript_interaction;
pub use state::external_session_changes;
use state::state_file_stamp;
pub use transcript_interaction::clean_selected_text;

use super::model::{
    notification_target, page_scroll_delta, question_key_captures, send_notification,
    sidebar_keys, Action, Focus,
    GuiState, KeyInput, ModelChoice, LayoutGeometry, NotificationTracker,
    ARROW_WIDTH, HEADER_HEIGHT, ROW_HEIGHT, SIDEBAR_WIDTH,
};
use super::theme::Theme;
use crate::{Config, Engine, EngineEvent, State};
use gpui::{
    point, prelude::*, px, App, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, ScrollHandle, Subscription, Window,
};
use gpui_component::input::{InputEvent, TextareaState};
use std::collections::HashMap;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

pub(super) const CARD_MARGIN: f32 = 10.0;

pub struct GuiView {
    pub model: GuiState,
    pub(super) theme: Theme,
    config: Config,
    engine: Arc<Engine>,
    control: Option<UnixListener>,
    reload_pending: Arc<AtomicBool>,
    reload_forced: bool,
    pending_control: Vec<UnixStream>,
    pub(super) pending_responses: Vec<(UnixStream, Vec<u8>)>,
    rx: Arc<Mutex<mpsc::Receiver<(String, EngineEvent)>>>,
    focus_handle: FocusHandle,
    input_state: Entity<TextareaState>,
    answer_state: Entity<TextareaState>,
    _answer_subscription: Subscription,
    transcript_scroll: ScrollHandle,
    help_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    sidebar_scroll_restored: bool,
    geometry: LayoutGeometry,
    separator_click: bool,
    resizing_sidebar: Option<f32>,
    picker_tx: mpsc::Sender<PathBuf>,
    picker_rx: Arc<Mutex<mpsc::Receiver<PathBuf>>>,
    pending_picks: Vec<PathBuf>,
    notifier: NotificationTracker,
    notified_state: State,
    state_stamp: Option<(std::time::SystemTime, u64)>,
    session_stamps: HashMap<String, Option<(std::time::SystemTime, u64)>>,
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
        control: Option<UnixListener>,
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
        let answer_state = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(1, 2).submit_on_enter(true).placeholder("Custom answer… (Enter submits)")
        });
        let answer_subscription = cx.subscribe(&answer_state, |this, entity, event: &InputEvent, cx| {
            match event {
                InputEvent::PressEnter { secondary: false, shift: false } => {
                    let value = entity.read(cx).value().to_string();
                    let action = this.model.answer_text(&value);
                    if matches!(action, Action::Reply { .. }) {
                        this.model.answer_input.clear();
                        this.clear_answer_input(cx);
                    }
                    this.submit_answer(action, cx);
                    cx.notify();
                }
                InputEvent::Change => {
                    this.model.answer_input = entity.read(cx).value().to_string();
                    cx.notify();
                }
                _ => {}
            }
        });
        let (picker_tx, picker_rx) = mpsc::channel();
        let picker_rx = Arc::new(Mutex::new(picker_rx));
        let mut model = GuiState::with_model(state.clone(), state_dir, &config.model, config.context_cap);
        model.refresh_context_cap(&config);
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
        let reload_pending = GuiView::reload_flag();
        let view = Self {
            model,
            theme,
            config: config.clone(),
            engine,
            control,
            reload_pending,
            reload_forced: false,
            pending_control: Vec::new(),
            pending_responses: Vec::new(),
            rx,
            focus_handle: cx.focus_handle(),
            input_state,
            answer_state,
            _answer_subscription: answer_subscription,
            transcript_scroll: ScrollHandle::new(),
            help_scroll: ScrollHandle::new(),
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
            separator_click: false,
            resizing_sidebar: None,
            picker_tx,
            picker_rx,
            pending_picks: Vec::new(),
            notifier: NotificationTracker::new(config.notifications),
            notified_state: state,
            state_stamp: state_file_stamp(state_dir),
            session_stamps: HashMap::new(),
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
                let update = this.update(cx, |view, cx| {
                    if !pending.is_empty() {
                        view.drain_events(pending, cx);
                    }
                    if !picked.is_empty() {
                        view.pending_picks.extend(picked);
                        cx.notify();
                    }
                    view.drain_control(cx);
                    view.check_reload();
                    view.sync_external_state(cx);
                    view.deliver_finished_children(cx);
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

    fn clear_answer_input(&mut self, cx: &mut Context<Self>) {
        if self.model.answer_input.is_empty() {
            return;
        }
        self.model.answer_input.clear();
        let should_clear = self.model.selected_agent()
            .is_none_or(|a| a.pending_question.is_none());
        if should_clear {
            let answer = self.answer_state.clone();
            if let Some(handle) = cx.windows().first().copied() {
                let _ = cx.update_window(handle, |_, window, app| {
                    let _ = answer.update(app, |state, cx| state.set_value("", window, cx));
                });
            }
        }
    }

    fn submit_answer(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Action::Reply { agent_id, text } = action {
            let status = match self.engine.reply(&agent_id, &text) {
                Ok(_) => format!("replied to {}", self.model.state.agents.iter()
                    .find(|a| a.id == agent_id).map(|a| a.name.as_str()).unwrap_or(&agent_id)),
                Err(e) => e,
            };
            self.model.status_line = status;
            cx.notify();
        }
    }

    fn sync_input_state(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input_state.clone();
        let value = value.to_string();
        let selected_id = self.model.selected_agent().map(|a| a.id.clone());
        let pending_question = selected_id.as_deref()
            .and_then(|id| self.engine.rt.state.lock().unwrap().agents.iter()
                .find(|a| a.id == id).and_then(|a| a.pending_question.clone()));
        if pending_question.is_none() {
            self.clear_answer_input(cx);
        }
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
        } else if self.model.selected_agent().is_some_and(|a| a.pending_question.is_some()) {
            "Answer in the question widget above…".into()
        } else {
            "Ask the selected agent…".into()
        };
        input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_value(value, window, cx);
        });
        self.answer_state.update(cx, |state, cx| state.set_placeholder("Custom answer… (Enter submits)", window, cx));
    }

    fn sync_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.in_input() && !self.model.palette_open && !self.model.help_open {
            let input = self.input_state.clone();
            input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    fn apply_help_scroll(&self) {
        let max_y = self.help_scroll.max_offset().y;
        let lines = self.model.help_scroll as f32 * crate::gui::model::HELP_ROW_HEIGHT;
        let y = (-px(lines)).max(-max_y).min(px(0.0));
        self.help_scroll.set_offset(point(px(0.0), y));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if self.handle_context_menu_key(k.key.as_str(), window, cx) {
            return;
        }
        let input = KeyInput {
            key: k.key.clone(),
            control: k.modifiers.control,
            alt: k.modifiers.alt,
            shift: k.modifiers.shift,
        };
        if self.model.palette_open || self.model.help_open {
            window.prevent_default();
            let action = self.model.handle_key(input);
            self.perform(action, window, cx);
            return;
        }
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
            || self.model.palette_open || self.model.help_open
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
            || (input.control && matches!(input.key.as_str(), "f" | "n" | "c" | "d" | "k" | "=" | "+" | "-" | "0"))
            || (self.model.model_picker_open && !input.control && !input.alt)
            || (input.key.as_str() == "?" && question_key_captures(self.model.in_input()))
            || matches!(input.key.as_str(), "tab" | "escape" | "enter" | "pageup" | "pagedown" | "f1");
        let sidebar_key = !modal && !self.model.in_input()
            && sidebar_keys().contains(&input.key.as_str());
        if !special && !sidebar_key {
            return;
        }
        window.prevent_default();
        if matches!(input.key.as_str(), "pageup" | "pagedown") && !modal && !slash && !mention {
            let delta = page_scroll_delta(
                self.transcript_scroll.bounds().size.height.as_f32(),
                input.key == "pagedown",
            );
            self.scroll_by_pixels(delta);
            cx.notify();
            return;
        }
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
}
