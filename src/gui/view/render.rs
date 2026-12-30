mod context_menu;
mod overlays;
mod sidebar;
mod transcript;

use super::GuiView;
use transcript::transcript_rows;
use crate::gui::model::{
    shorten, status_bar_parts, window_title, Action, LayoutGeometry, ROW_HEIGHT, ARROW_WIDTH,
    HEADER_HEIGHT, STATUS_HEIGHT,
};
use crate::gui::theme::{RADIUS_LG, SPACE_LG};
use gpui::{div, prelude::*, px, Context, MouseButton, Render, Window};
use gpui_component::input::Textarea;
use gpui_component::ActiveTheme;

use super::CARD_MARGIN;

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
        let prompt_prefix = if self.model.prompt_workspace.is_some() {
            "sys> "
        } else if self.model.prompt_dir.is_some() {
            "dir> "
        } else {
            "❯  "
        };
        let (status_left, _, status_right, _) = status_bar_parts(&self.model);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_row()
            .overflow_hidden()
            .bg(c.bg)
            .text_color(c.fg)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this: &mut Self, action: &transcript_rows::ToggleTranscriptLine, _window, cx| {
                this.model.toggle_line_expand(action.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this: &mut Self, action: &transcript_rows::OpenTranscriptMenu, _window, cx| {
                this.open_message_context_menu(action.index, action.x, action.y, cx);
            }))
            .on_action(cx.listener(|this: &mut Self, action: &transcript_rows::ToggleToolExpand, _window, cx| {
                this.model.toggle_tool_expand(action.0);
                cx.notify();
            }))
            .capture_key_down(cx.listener(GuiView::on_key_down))
            .id("ordust-root")
            .on_click(cx.listener(GuiView::on_click))
            .on_mouse_down(MouseButton::Right, cx.listener(GuiView::on_aux_click))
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
                            .child(if self.model.history_open {
                                self.render_history_overlay(cx).into_any_element()
                            } else if self.model.model_picker_open {
                                self.render_model_picker(cx).into_any_element()
                            } else {
                                self.sync_transcript();
                                if self.model.active_lines().unwrap_or(&[]).is_empty() {
                                    self.render_transcript(window, cx).into_any_element()
                                } else {
                                    self.render_transcript_list(cx).into_any_element()
                                }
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
                                    .border_color(if self.model.in_input() { c.accent } else { c.border })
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
                            .justify_between()
                            .px(px(8.0))
                            .gap(px(4.0))
                            .border_t_1()
                            .border_color(c.border)
                            .bg(c.sidebar_bg)
                            .font_family(mono)
                            .text_xs()
                            .text_color(c.muted)
                            .child(
                                div().flex().items_center().min_w(px(0.0)).flex_shrink_1().gap(px(4.0)).overflow_hidden()
                                    .when(self.model.inspect_mode, |s| s
                                        .child(div().min_w(px(0.0)).truncate().text_color(c.accent)
                                            .child(crate::gui::model::INSPECT_HINT))
                                        .child(div().flex_shrink_0().text_color(c.muted).child("|")))
                                    .child(div().min_w(px(0.0)).truncate().child(status_left)),
                            )
                            .child(
                                div().flex().items_center().justify_end().min_w(px(0.0)).flex_shrink_0().gap(px(6.0)).overflow_hidden()
                                    .child(div().min_w(px(0.0)).truncate().child(status_right))
                                    .when(!self.model.status_line.is_empty(), |s| s.child(
                                        div().flex_shrink_0().whitespace_nowrap()
                                            .text_color(if self.model.status_line == "copied" { c.done } else { c.accent })
                                            .child(shorten(&self.model.status_line, 40)),
                                    )),
                            ),
                    ),
            )
            .child(if self.model.palette_open {
                self.render_command_palette(cx).into_any_element()
            } else if self.model.help_open {
                self.render_help_overlay(cx).into_any_element()
            } else {
                div().into_any_element()
            })
            .child(self.render_context_menu(window, cx))
            .when(self.model.inspect_mode, |s| s.child(
                div().absolute().top_0().left_0().size_full().id("inspect-capture")
                    .on_mouse_down(MouseButton::Left, cx.listener(GuiView::on_inspect_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(GuiView::on_inspect_mouse_down))
                    .on_click(cx.listener(|_this, _ev, _window, cx| cx.stop_propagation())),
            ))
    }
}
