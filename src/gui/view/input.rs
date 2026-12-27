use super::{GuiView, CARD_HEADER_HEIGHT, CARD_MARGIN};
use crate::gui::model::{hit_test_slash, wheel_scroll_lines, STATUS_HEIGHT, TRANSCRIPT_LINE_HEIGHT};
use gpui::{
    point, px, ClickEvent, Context, MouseDownEvent, MouseMoveEvent, MouseUpEvent, MouseButton,
    ScrollDelta, ScrollEvent, Window,
};

impl GuiView {
    pub(super) fn transcript_y(&self, y: f32) -> f32 {
        y - (CARD_MARGIN + CARD_HEADER_HEIGHT + 12.0)
    }

    pub(super) fn transcript_viewport_lines(&self, window: &Window) -> usize {
        let available = window.bounds().size.height.as_f32()
            - CARD_MARGIN * 2.0 - CARD_HEADER_HEIGHT - self.model.input_row_height() - STATUS_HEIGHT - 40.0;
        ((available / TRANSCRIPT_LINE_HEIGHT).ceil() as usize).max(1)
    }

    pub(super) fn visible_line_at(&self, y: f32, window: &Window) -> Option<usize> {
        self.model.visible_line_at_y(
            self.transcript_y(y),
            TRANSCRIPT_LINE_HEIGHT,
            self.transcript_viewport_lines(window),
        )
    }

    pub(super) fn on_transcript_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_transcript_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && event.dragging() {
            if let Some(line) = self.visible_line_at(event.position.y.as_f32(), _window) {
                self.model.extend_selection(line);
                cx.notify();
            }
        }
    }

    pub(super) fn on_transcript_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        cx.stop_propagation();
    }

    pub(super) fn swallow_mouse_down(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
    }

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

    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => p.y.as_f32(),
            ScrollDelta::Lines(p) => p.y * 20.0,
        };
        let lines = wheel_scroll_lines(dy);
        if self.model.help_open {
            if lines != 0 {
                self.model.scroll_help(-lines as isize);
                self.apply_help_scroll();
                cx.notify();
            }
            return;
        }
        if lines != 0 {
            self.model.scroll_transcript(lines);
            self.apply_scroll_offset();
            cx.notify();
        }
    }
}
