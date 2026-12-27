use super::GuiView;
use crate::gui::model::hit_test_slash;
use gpui::{
    point, px, ClickEvent, Context, MouseDownEvent, MouseMoveEvent, MouseUpEvent, MouseButton,
    Window,
};

impl GuiView {
    pub(super) fn on_drop_paths(&mut self, paths: &gpui::ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_separator_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.resizing_sidebar = Some(self.model.sidebar_width - event.position.x.as_f32());
            self.separator_click = true;
        }
        cx.stop_propagation();
    }

    pub(super) fn on_root_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(offset) = self.resizing_sidebar {
            if event.dragging() {
                let width = self.model.set_sidebar_width(event.position.x.as_f32() - offset);
                self.geometry.sidebar_width = width;
                cx.notify();
            }
        }
    }

    pub(super) fn on_root_mouse_up(&mut self, _event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.resizing_sidebar.take().is_some() {
            self.perform(crate::gui::model::Action::SaveUi, window, cx);
        }
    }

    pub(super) fn on_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.bounds().size;
        if self.handle_context_menu_click(
            event.position().x.as_f32(),
            event.position().y.as_f32(),
            size.width.as_f32(),
            size.height.as_f32(),
            window,
            cx,
        ) {
            return;
        }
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
}
