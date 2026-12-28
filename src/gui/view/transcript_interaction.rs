use super::super::model::{at_bottom, clamp_scroll_px, wheel_scroll_lines};
use super::GuiView;
use gpui::{
    point, px, ClipboardItem, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ScrollDelta, ScrollEvent, Window,
};

impl GuiView {
    pub(super) fn apply_scroll_offset(&self) {
        if self.model.auto_follow {
            self.transcript_scroll.scroll_to_bottom();
            return;
        }
        let y = clamp_scroll_px(
            self.transcript_scroll.offset().y.as_f32(),
            self.transcript_scroll.max_offset().y.as_f32(),
        );
        self.transcript_scroll.set_offset(point(px(0.0), px(y)));
    }

    pub(super) fn scroll_by_pixels(&self, delta: f32) {
        let max = self.transcript_scroll.max_offset().y.as_f32();
        let y = clamp_scroll_px(self.transcript_scroll.offset().y.as_f32() + delta, max);
        self.transcript_scroll.set_offset(point(px(0.0), px(y)));
    }

    pub(super) fn click_transcript_line(&mut self, index: usize, cx: &mut Context<Self>) {
        self.dragging = true;
        self.transcript_click = true;
        self.pending_click_line = None;
        self.pending_toggle_line = None;
        self.model.start_selection(index);
        if self.model.line_needs_toggle(index) {
            self.pending_toggle_line = Some(index);
        } else {
            self.pending_click_line = Some(index);
        }
        cx.notify();
    }

    pub(super) fn drag_over_line(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.dragging {
            self.model.extend_selection(index);
            if self.model.selection_range().is_some_and(|(a, b)| a != b) {
                self.pending_click_line = None;
                self.pending_toggle_line = None;
            }
            cx.notify();
        }
    }

    pub(super) fn on_transcript_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.dragging = true;
            self.transcript_click = true;
            self.pending_click_line = None;
            self.pending_toggle_line = None;
        }
        cx.stop_propagation();
    }

    pub(super) fn on_transcript_mouse_move(&mut self, _event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            cx.notify();
        }
    }

    pub(super) fn on_transcript_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        if let Some(line) = self.pending_toggle_line.take() {
            self.model.clear_selection();
            self.model.toggle_line_expand(line);
            cx.notify();
        } else if self.pending_click_line.take().is_some() {
            self.model.clear_selection();
            cx.notify();
        } else if self.model.selection_range().is_some_and(|(a, b)| a != b) {
            let text = self.model.copy_drag_selection();
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    pub(super) fn swallow_mouse_down(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
    }

    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.model.help_open {
            let dy = match event.delta {
                ScrollDelta::Pixels(p) => p.y.as_f32(),
                ScrollDelta::Lines(p) => p.y * 20.0,
            };
            let lines = wheel_scroll_lines(dy);
            if lines != 0 {
                self.model.scroll_help(-lines as isize);
                self.apply_help_scroll();
                cx.notify();
            }
            return;
        }
        let offset = self.transcript_scroll.offset().y.as_f32();
        let max = self.transcript_scroll.max_offset().y.as_f32();
        let bottom = at_bottom(offset, max);
        self.model.auto_follow = bottom;
        self.model.scroll = if bottom {
            self.model.transcript_len()
        } else {
            self.transcript_scroll.top_item().min(self.model.transcript_len())
        };
        cx.notify();
    }
}
