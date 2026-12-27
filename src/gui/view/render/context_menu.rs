use super::super::GuiView;
use crate::gui::components::popover;
use crate::gui::model::{CONTEXT_MENU_HINT_HEIGHT, CONTEXT_MENU_PAD, CONTEXT_MENU_ROW_HEIGHT};
use crate::gui::theme::{RADIUS_SM, SPACE_MD};
use gpui::{div, prelude::*, px, Context, MouseButton, Window};
use gpui_component::ActiveTheme;

impl GuiView {
    pub(super) fn render_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let menu = &self.model.context_menu;
        if !menu.is_open() || menu.items.is_empty() {
            return div().h(px(0.0)).w(px(0.0));
        }
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let size = window.bounds().size;
        let (left, top) = menu.rect(size.width.as_f32(), size.height.as_f32());
        let mut rows = div().w_full().flex().flex_col();
        for (i, item) in menu.items.iter().enumerate() {
            let active = i == menu.selected;
            let fg = if !item.enabled {
                c.muted
            } else if item.destructive {
                c.error
            } else if active {
                c.accent
            } else {
                c.fg
            };
            rows = rows.child(
                div()
                    .id(format!("ctx-item-{}", i))
                    .h(px(CONTEXT_MENU_ROW_HEIGHT))
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(SPACE_MD))
                    .rounded(px(RADIUS_SM))
                    .bg(if active { c.selected } else { c.card_bg })
                    .hover(move |s| s.bg(if active { c.selected } else { c.hover }))
                    .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        cx.stop_propagation();
                        if let Some(action) = this.model.context_menu.choose(i) {
                            this.perform(action, window, cx);
                        }
                        cx.notify();
                    }))
                    .font_family(mono.clone())
                    .text_sm()
                    .text_color(fg)
                    .child(div().w(px(14.0)).flex_shrink_0().child(if active { "▸" } else { " " }))
                    .child(div().flex_1().min_w(px(0.0)).truncate().child(item.label.clone())),
            );
        }
        let menu_el = popover(menu.width(size.width.as_f32()), &c)
            .max_h(px(menu.height()))
            .px(px(CONTEXT_MENU_PAD))
            .py(px(CONTEXT_MENU_PAD))
            .child(rows)
            .child(
                div()
                    .h(px(CONTEXT_MENU_HINT_HEIGHT))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(px(SPACE_MD))
                    .border_t_1()
                    .border_color(c.border)
                    .text_xs()
                    .text_color(c.muted)
                    .child(menu.hint.clone()),
            );
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _ev, _window, cx| {
                cx.stop_propagation();
            }))
            .child(menu_el)
    }
}
