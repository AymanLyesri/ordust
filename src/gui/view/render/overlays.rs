use super::super::GuiView;
use crate::gui::components::{badge, empty_state, list_row, modal_backdrop, modal_card, modal_header};
use crate::gui::model::{
    bindings_for, HELP_ROW_HEIGHT, HELP_WIDTH, KEYMAP, PALETTE_ROW_HEIGHT, PALETTE_WIDTH, SECTIONS,
};
use crate::gui::theme::{SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Context, InteractiveElement, MouseButton};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, StyledExt as _};

impl GuiView {
    pub(super) fn render_command_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let items = self.model.palette_items();
        let selected = self.model.palette_selected.min(items.len().saturating_sub(1));
        let query = if self.model.palette_query.is_empty() {
            "Search commands…".to_string()
        } else {
            format!("{}▏", self.model.palette_query)
        };
        let mut list = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .overflow_y_scrollbar()
            .py(px(SPACE_XS));
        for (i, cmd) in items.iter().enumerate() {
            let active = i == selected;
            let label = cmd.label;
            let hint = cmd.hint;
            list = list.child(
                list_row(format!("palette-row-{}", i), active, &c)
                    .h(px(PALETTE_ROW_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_l_2()
                    .border_color(if active { c.accent } else { c.border.opacity(0.0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        cx.stop_propagation();
                        let action = this.model.palette_execute(i);
                        this.perform(action, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w(px(0.0))
                            .truncate()
                            .font_family(mono.clone())
                            .child(
                                div()
                                    .w(px(14.0))
                                    .flex_shrink_0()
                                    .text_sm()
                                    .text_color(if active { c.accent } else { c.muted })
                                    .child(if active { "▸" } else { " " }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if active { c.accent } else { c.fg })
                                    .child(label),
                            ),
                    )
                    .child(
                        badge(
                            hint,
                            if active { c.button_fg } else { c.muted },
                            if active { c.primary_bg } else { c.tool_bg },
                        )
                        .flex_shrink_0(),
                    ),
            );
        }
        if items.is_empty() {
            list = list.child(empty_state("no matching commands", &c));
        }
        modal_backdrop(&c)
            .id("palette-backdrop")
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.model.close_palette();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                modal_card(PALETTE_WIDTH, &c)
                    .id("palette-card")
                    .on_click(cx.listener(|_this, _ev, _window, cx| cx.stop_propagation()))
                    .child(modal_header(
                        "Command palette",
                        "type to filter · ↑/↓ select · Enter run · Esc close",
                        &c,
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(SPACE_LG))
                            .py(px(SPACE_MD))
                            .border_b_1()
                            .border_color(c.border)
                            .bg(c.tool_bg)
                            .font_family(mono)
                            .text_sm()
                            .text_color(if self.model.palette_query.is_empty() { c.muted } else { c.fg })
                            .child(format!("❯  {}", query)),
                    )
                    .child(list)
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(SPACE_LG))
                            .py(px(SPACE_SM))
                            .border_t_1()
                            .border_color(c.border)
                            .bg(c.sidebar_bg)
                            .text_xs()
                            .text_color(c.muted)
                            .child(format!("{} commands · Ctrl+K or Esc to close", items.len())),
                    ),
            )
    }

    pub(super) fn render_help_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let mut body = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .px(px(SPACE_LG))
            .py(px(SPACE_MD))
            .gap_1();
        for section in SECTIONS {
            body = body.child(
                div()
                    .pt(px(SPACE_SM))
                    .pb(px(SPACE_XS))
                    .text_xs()
                    .font_semibold()
                    .text_color(c.accent)
                    .child(*section),
            );
            for b in bindings_for(section) {
                body = body.child(
                    div()
                        .h(px(HELP_ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .border_b_1()
                        .border_color(c.border.opacity(0.35))
                        .child(
                            div()
                                .w(px(220.0))
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .child(
                                    badge(b.keys, c.fg, c.tool_bg)
                                        .border_1()
                                        .border_color(c.border),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_xs()
                                .text_color(c.muted)
                                .child(b.description),
                        ),
                );
            }
        }
        modal_backdrop(&c)
            .id("help-backdrop")
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.model.close_help();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                modal_card(HELP_WIDTH, &c)
                    .id("help-card")
                    .on_click(cx.listener(|_this, _ev, _window, cx| cx.stop_propagation()))
                    .child(modal_header(
                        "Keyboard shortcuts",
                        "↑/↓ or PgUp/PgDn scroll · Esc close",
                        &c,
                    ))
                    .child(
                        div()
                            .id("help-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .track_scroll(&self.help_scroll)
                            .overflow_y_scrollbar()
                            .child(body),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(SPACE_LG))
                            .py(px(SPACE_SM))
                            .border_t_1()
                            .border_color(c.border)
                            .bg(c.sidebar_bg)
                            .text_xs()
                            .text_color(c.muted)
                            .child(format!(
                                "{} shortcuts · Ctrl+K command palette · ? / F1 help",
                                KEYMAP.len()
                            )),
                    ),
            )
    }
}
