use super::{CARD_HEADER_HEIGHT, CARD_MARGIN};
use crate::gui::model::{hit_test, ClickTarget, KeyInput, TreeRow};
use gpui::{ClickEvent, Context, Window};

impl super::GuiView {
    pub(super) fn handle_context_menu_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.model.context_menu.is_open()
            || !matches!(key, "up" | "down" | "tab" | "enter" | "escape")
        {
            return false;
        }
        window.prevent_default();
        let action = self.model.handle_key(KeyInput {
            key: key.to_string(),
            control: false,
            alt: false,
            shift: false,
        });
        self.perform(action, window, cx);
        true
    }

    pub(super) fn handle_context_menu_click(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.model.context_menu.is_open() {
            return false;
        }
        if let Some(index) = self.model.context_menu.hit_test(x, y, w, h) {
            if let Some(action) = self.model.context_menu.choose(index) {
                self.perform(action, window, cx);
            }
            cx.notify();
            return true;
        }
        if self.model.context_menu.click_outside(x, y, w, h) {
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn on_aux_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !event.is_right_click() && !event.is_secondary() {
            return;
        }
        let size = window.bounds().size;
        let w = size.width.as_f32();
        let h = size.height.as_f32();
        let pos = event.position();
        let x = pos.x.as_f32();
        let y = pos.y.as_f32();
        if self.model.context_menu.contains(x, y, w, h) {
            return;
        }
        self.model.close_context_menu();
        let target = hit_test(x, y, &self.geometry, &self.model.rows);
        if let ClickTarget::SidebarRow(index) = target {
            if matches!(self.model.rows.get(index), Some(TreeRow::Workspace { .. }))
                && self.model.open_workspace_context_menu(index, x, y)
            {
                cx.notify();
                return;
            }
        }
        if x >= self.model.sidebar_width + 5.0
            && y >= CARD_MARGIN + CARD_HEADER_HEIGHT
            && y < self.geometry.input_top
        {
            if let Some(line) = self.visible_line_at(y, window) {
                if self.model.open_transcript_context_menu(line, x, y) {
                    cx.notify();
                    return;
                }
            }
        }
        cx.notify();
    }
}
