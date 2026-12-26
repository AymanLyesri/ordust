use super::model::{
    format_tree_row, hit_test, Action, Focus, GuiState, KeyInput, TreeRow,
    LayoutGeometry, TranscriptKind, FOOTER_HEIGHT, HEADER_HEIGHT, HELP, INPUT_HEIGHT, ROW_HEIGHT,
    SIDEBAR_WIDTH,
};
use crate::{create_workspace, Config, Engine, EngineEvent, State};
use gpui::{
    div, point, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, Render, ScrollDelta, ScrollEvent, ScrollHandle, Subscription, Window,
};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    scroll::Scrollbar,
    ActiveTheme, StyledExt as _,
};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

pub struct GuiView {
    pub model: GuiState,
    engine: Arc<Engine>,
    rx: Arc<Mutex<mpsc::Receiver<(String, EngineEvent)>>>,
    focus_handle: FocusHandle,
    input_state: Entity<InputState>,
    transcript_scroll: ScrollHandle,
    geometry: LayoutGeometry,
    state_dir: PathBuf,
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
            model: GuiState::with_model(state, state_dir, &config.model),
            engine,
            rx,
            focus_handle: cx.focus_handle(),
            input_state,
            transcript_scroll: ScrollHandle::new(),
            geometry: LayoutGeometry {
                sidebar_width: SIDEBAR_WIDTH,
                header_height: HEADER_HEIGHT,
                row_height: ROW_HEIGHT,
                row_count: 0,
                input_top: 0.0,
                footer_top: 0.0,
            },
            state_dir: state_dir.clone(),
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
        for (id, ev) in pending {
            self.model.apply_event(&id, &ev);
        }
        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
        self.model.sync_queued(self.engine.queued_counts());
        cx.notify();
    }

    fn sync_input_state(&self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input_state.clone();
        let value = value.to_string();
        input.update(cx, |state, cx| state.set_value(value, window, cx));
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
            Action::NewWorkspace { path } => {
                let mut state = self.engine.rt.state.lock().unwrap();
                let status = match create_workspace(&self.state_dir, &mut state, &path) {
                    Ok(agent) => {
                        let name = agent.name.clone();
                        let id = agent.id.clone();
                        self.model.refresh_state(state.clone());
                        self.model.select_agent(&id);
                        format!("created workspace {}", name)
                    }
                    Err(e) => e,
                };
                self.model.status_line = status;
                self.sync_input_state("", window, cx);
            }
        }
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
        if input.control && (input.key == "c" || input.key == "d") {
            window.prevent_default();
            self.perform(Action::Quit, window, cx);
            return;
        }
        let special = matches!(input.key.as_str(), "tab" | "escape" | "enter" | "pageup" | "pagedown");
        let sidebar_key = !self.model.in_input()
            && matches!(input.key.as_str(), "up" | "down" | "j" | "k" | "q" | "w");
        if !special && !sidebar_key {
            return;
        }
        window.prevent_default();
        let key_name = input.key.clone();
        let action = self.model.handle_key(input);
        if matches!(action, Action::Submit { .. } | Action::NewWorkspace { .. }) || action == Action::Quit {
            self.perform(action, window, cx);
            return;
        }
        if matches!(key_name.as_str(), "pageup" | "pagedown") {
            self.apply_scroll_offset();
        }
        if action == Action::Redraw && self.model.prompt_dir.is_some() {
            self.sync_input_state(&self.model.input, window, cx);
        }
        self.perform(action, window, cx);
    }

    fn on_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos = event.position();
        let target = hit_test(pos.x.as_f32(), pos.y.as_f32(), &self.geometry);
        let action = self.model.click_target(target);
        if action == Action::Redraw && self.model.prompt_dir.is_some() {
            self.sync_input_state(&self.model.input, window, cx);
        }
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
            cx.notify();
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors.clone();
        let mut col = div()
            .w(px(SIDEBAR_WIDTH))
            .min_w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.secondary)
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .text_xs()
                    .font_semibold()
                    .text_color(colors.muted_foreground)
                    .child("WORKSPACES")
                    .child("+"),
            );
        for (i, row) in self.model.rows.iter().enumerate() {
            let selected = i == self.model.selected;
            let queued = self.model.queued.get(&match row {
                TreeRow::Agent { agent, .. } => agent.id.clone(),
                TreeRow::Workspace(_) => String::new(),
            }).copied().unwrap_or(0);
            let text = format_tree_row(row, queued);
            let color = match row {
                TreeRow::Agent { agent, .. } => match agent.status.as_str() {
                    "working" => colors.warning,
                    "done" => colors.success,
                    "error" => colors.danger,
                    "idle" => colors.muted_foreground,
                    _ => colors.foreground,
                },
                TreeRow::Workspace(_) => colors.foreground,
            };
            col = col.child(
                div()
                    .h(px(ROW_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .bg(if selected { colors.accent } else { colors.secondary })
                    .text_color(color)
                    .text_sm()
                    .child(text),
            );
        }
        col.id("sidebar-rows").overflow_y_scroll()
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors.clone();
        let lines = self.model.transcript_lines();
        let mut body = div().flex().flex_col().px_4().py_2().gap_1();
        if lines.is_empty() {
            body = body.child(
                div().text_color(colors.muted_foreground).text_sm()
                    .child("Press w or + to create a workspace, then Enter to send a prompt."),
            );
        }
        for line in lines {
            let (prefix, color) = match line.kind {
                TranscriptKind::User => ("you: ", colors.success),
                TranscriptKind::Assistant => ("", colors.foreground),
                TranscriptKind::ToolCall => ("tool ", colors.accent),
                TranscriptKind::ToolResult => ("result ", colors.muted_foreground),
                TranscriptKind::Error => ("error: ", colors.danger),
            };
            body = body.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(color)
                    .child(format!("{}{}", prefix, line.text)),
            );
        }
        div()
            .flex_1()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .size_full()
                    .id("transcript-scroll")
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .on_scroll(cx.listener(Self::on_scroll))
                    .child(body),
            )
            .child(Scrollbar::vertical(&self.transcript_scroll))
    }
}

impl Render for GuiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("ordust");
        let colors = cx.theme().colors.clone();
        let height = window.bounds().size.height.as_f32();
        self.geometry = LayoutGeometry {
            sidebar_width: SIDEBAR_WIDTH,
            header_height: HEADER_HEIGHT,
            row_height: ROW_HEIGHT,
            row_count: self.model.rows.len(),
            input_top: height - INPUT_HEIGHT - FOOTER_HEIGHT,
            footer_top: height - FOOTER_HEIGHT,
        };
        let prompt_prefix = if self.model.prompt_dir.is_some() { "dir> " } else { "> " };
        let footer = format!("model: {} | {} | {}", self.model.model, self.model.status_line, HELP);
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(colors.background)
            .text_color(colors.foreground)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .id("ordust-root")
            .on_click(cx.listener(Self::on_click))
            .child(self.render_sidebar(cx))
            .child(div().w(px(1.0)).min_w(px(1.0)).h_full().bg(colors.border))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.render_transcript(cx))
                    .child(
                        div()
                            .h(px(INPUT_HEIGHT))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .border_t_1()
                            .border_color(colors.border)
                            .child(div().text_color(colors.accent).child(prompt_prefix))
                            .child(
                                Input::new(&self.input_state)
                                    .bordered(false)
                                    .appearance(false)
                                    .flex_1()
                                    .h(px(28.0)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(FOOTER_HEIGHT))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px_3()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(footer),
                    ),
            )
    }
}
