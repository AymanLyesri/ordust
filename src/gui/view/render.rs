mod sidebar;
mod transcript;

use super::GuiView;
use crate::gui::components::{button, pill, ButtonKind};
use crate::gui::model::{
    compact_path, shorten, status_bar_parts, status_glyph_at, window_title, Action, LayoutGeometry,
    ROW_HEIGHT, ARROW_WIDTH, HEADER_BUTTON_GAP, HEADER_BUTTON_LEFT, HEADER_BUTTON_WIDTH,
    HEADER_HEIGHT, HEADER_STOP_TREE_WIDTH, STATUS_HEIGHT,
};
use crate::gui::theme::{RADIUS_LG, SPACE_LG, SPACE_MD};
use gpui::{div, prelude::*, px, Context, MouseButton, Render, Window};
use gpui_component::input::Textarea;
use gpui_component::ActiveTheme;

use super::{CARD_HEADER_HEIGHT, CARD_MARGIN};

impl Render for GuiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title(&window_title(&self.model.state));
        if let Some(id) = self.pending_focus.take() {
            self.model.select_agent(&id);
            window.activate_window();
        }
        self.sync_sidebar_scroll();
        window.set_rem_size(px(self.theme.font_size));
        if !self.pending_picks.is_empty() {
            let picks = std::mem::take(&mut self.pending_picks);
            for path in picks {
                self.perform(Action::NewWorkspace { path }, window, cx);
            }
        }
        let height = window.bounds().size.height.as_f32();
        let sidebar_width = self.model.sidebar_width;
        let input_height = self.model.input_row_height();
        self.geometry = LayoutGeometry {
            sidebar_width,
            header_height: HEADER_HEIGHT,
            row_height: ROW_HEIGHT,
            arrow_width: ARROW_WIDTH,
            row_count: self.model.rows.len(),
            input_top: height - STATUS_HEIGHT - input_height,
            footer_top: height - STATUS_HEIGHT,
        };
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let agent = self.model.selected_agent().cloned();
        let label = format!("{}/{}", self.model.effective_provider(), self.model.effective_model());
        let header = match &agent {
            Some(a) => format!("{} {}  ·  {}  ·  {}", status_glyph_at(&a.status, self.model.spinner_tick), a.name, shorten(&label, 42), compact_path(&a.cwd, 48)),
            None => format!("ordust  ·  {}", shorten(&label, 42)),
        };
        let header_color = agent.as_ref().map(|a| self.theme.status_color(&a.status)).unwrap_or(c.muted);
        let cancellable = agent.as_ref().is_some_and(|a| a.status == "working" || a.status == "blocked");
        let prompt_prefix = if self.model.prompt_workspace.is_some() {
            "sys> "
        } else if self.model.prompt_dir.is_some() {
            "dir> "
        } else {
            "❯  "
        };
        let (status_left, status_bar, status_right, status_level) = status_bar_parts(&self.model);
        let status_bar_color = match status_level {
            2 => c.error,
            1 => c.warn,
            _ => c.muted,
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .bg(c.bg)
            .text_color(c.fg)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(GuiView::on_key_down))
            .id("ordust-root")
            .on_click(cx.listener(GuiView::on_click))
            .on_mouse_move(cx.listener(GuiView::on_root_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(GuiView::on_root_mouse_up))
            .on_drop(cx.listener(GuiView::on_drop_paths))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .id("sidebar-separator")
                    .w(px(5.0))
                    .min_w(px(5.0))
                    .h_full()
                    .flex()
                    .justify_center()
                    .hover(|s| s.bg(c.selected))
                    .on_mouse_down(MouseButton::Left, cx.listener(GuiView::on_separator_mouse_down))
                    .child(div().w(px(1.0)).h_full().bg(c.border)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .mx(px(CARD_MARGIN))
                            .mt(px(CARD_MARGIN))
                            .rounded(px(RADIUS_LG))
                            .overflow_hidden()
                            .border_1()
                            .border_color(c.border)
                            .bg(c.card_bg)
                            .flex()
                            .flex_col()
                            .child({
                                let mut header_row = div()
                                    .h(px(CARD_HEADER_HEIGHT))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pl(px(HEADER_BUTTON_LEFT - CARD_MARGIN - 5.0))
                                    .pr(px(SPACE_LG))
                                    .border_b_1()
                                    .border_color(c.border)
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(header_color);
                                if cancellable {
                                    header_row = header_row.child(
                                        div().w(px(HEADER_BUTTON_WIDTH)).flex_shrink_0()
                                            .child(button("stop-turn", "■ Stop", ButtonKind::Danger, &c)),
                                    );
                                } else {
                                    header_row = header_row.child(div().w(px(HEADER_BUTTON_WIDTH)).flex_shrink_0());
                                }
                                header_row = header_row.child(
                                    div().w(px(HEADER_BUTTON_WIDTH)).flex_shrink_0()
                                        .ml(px(HEADER_BUTTON_GAP))
                                        .child(button("spawn-child", "+ child", ButtonKind::Secondary, &c)),
                                );
                                if self.model.subtree_active() {
                                    header_row = header_row.child(
                                        div().w(px(HEADER_STOP_TREE_WIDTH)).flex_shrink_0()
                                            .ml(px(HEADER_BUTTON_GAP))
                                            .child(button("stop-subtree", "■ Stop tree", ButtonKind::Danger, &c)),
                                    );
                                } else {
                                    header_row = header_row.child(
                                        div().w(px(HEADER_STOP_TREE_WIDTH)).flex_shrink_0().ml(px(HEADER_BUTTON_GAP)),
                                    );
                                }
                                header_row = header_row.child(div().flex_1().min_w(px(0.0)).truncate().child(shorten(&header, 120)));
                                if let Some(ws_id) = self.model.selected_workspace() {
                                    let verify_id = ws_id.clone();
                                    let editor_id = ws_id.clone();
                                    header_row = header_row
                                        .child(button("ws-verify-btn", "verify", ButtonKind::Secondary, &c)
                                            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                this.perform(Action::VerifyWorkspace { workspace_id: verify_id.clone() }, window, cx);
                                            })))
                                        .child(button("ws-editor-btn", "open", ButtonKind::Secondary, &c)
                                            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                this.perform(Action::OpenEditor { workspace_id: editor_id.clone() }, window, cx);
                                            })))
                                        .child(button("ws-land-btn", "land", ButtonKind::Secondary, &c)
                                            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                            .on_click(cx.listener(|this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                let action = this.model.start_land();
                                                this.perform(action, window, cx);
                                            })));
                                }
                                let mode_tone = match self.model.permission_mode.as_str() {
                                    "auto" => "accent",
                                    "strict" => "done",
                                    _ => "warn",
                                };
                                header_row.child(pill(format!("mode:{}", self.model.permission_mode), mode_tone, &c))
                            })
                            .child(if self.model.history_open {
                                self.render_history_overlay(cx).into_any_element()
                            } else if self.model.model_picker_open {
                                self.render_model_picker(cx).into_any_element()
                            } else {
                                self.render_transcript(window, cx).into_any_element()
                            })
                            .child(if self.model.search_open && !self.model.history_open {
                                self.render_search_bar(cx).into_any_element()
                            } else {
                                div().h(px(0.0)).into_any_element()
                            })
                            .child(if self.model.slash_popover_visible() {
                                self.render_slash_popover(cx).into_any_element()
                            } else if self.model.mention_popover_visible() {
                                self.render_mention_popover(cx).into_any_element()
                            } else {
                                div().h(px(0.0)).into_any_element()
                            })
                            .child(if let Some(detail) = self.model.queue_detail() {
                                div()
                                    .h(px(22.0))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .px(px(SPACE_LG))
                                    .border_t_1()
                                    .border_color(c.border)
                                    .bg(c.tool_bg)
                                    .text_xs()
                                    .text_color(c.warn)
                                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().text_ellipsis().child(detail))
                                    .into_any_element()
                            } else {
                                div().h(px(0.0)).into_any_element()
                            })
                            .child(
                                div()
                                    .h(px(input_height))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px(px(SPACE_LG))
                                    .border_t_1()
                                    .border_color(c.border)
                                    .bg(c.card_bg)
                                    .child(div().flex_shrink_0().font_family(mono.clone()).text_base()
                                        .text_color(if self.model.in_input() { c.accent } else { c.muted })
                                        .child(prompt_prefix))
                                    .child(
                                        Textarea::new(&self.input_state)
                                            .bordered(false)
                                            .appearance(false)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .h(px((input_height - SPACE_LG as f32).max(30.0))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(STATUS_HEIGHT))
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px(px(SPACE_LG))
                            .gap(px(SPACE_MD))
                            .border_t_1()
                            .border_color(c.border)
                            .bg(c.sidebar_bg)
                            .font_family(mono)
                            .text_xs()
                            .text_color(c.muted)
                            .child(div().flex_1().min_w(px(0.0)).overflow_hidden().truncate().child(status_left))
                            .when(!self.model.status_line.is_empty(), |s| s.child(
                                div().flex_shrink_0().overflow_hidden().truncate()
                                    .text_color(if self.model.status_line == "copied" { c.done } else { c.accent })
                                    .child(shorten(&self.model.status_line, 40)),
                            ))
                            .child(div().flex_shrink_0().text_color(status_bar_color).child(status_bar))
                            .child(div().min_w(px(0.0)).flex_shrink_1().overflow_hidden().truncate().child(status_right)),
                    ),
            )
    }
}
