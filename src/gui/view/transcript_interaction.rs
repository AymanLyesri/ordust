use super::super::model::{at_bottom, clamp_scroll_px, follow_after_scroll, scroll_after_delta, wheel_scroll_lines};
use super::GuiView;
use gpui::{point, px, Context, MouseDownEvent, ScrollDelta, ScrollEvent, Window};

pub fn clean_selected_text(text: &str) -> String {
    text.replace('\u{200b}', "")
}

impl GuiView {
    pub(super) fn apply_scroll_offset(&mut self) {
        let offset = self.transcript_scroll.offset().y.as_f32();
        let max = self.transcript_scroll.max_offset().y.as_f32();
        if follow_after_scroll(self.model.auto_follow, offset, max) {
            self.transcript_scroll.scroll_to_bottom();
            return;
        }
        self.model.auto_follow = false;
        let y = clamp_scroll_px(offset, max);
        self.transcript_scroll.set_offset(point(px(0.0), px(y)));
    }

    pub(super) fn scroll_by_pixels(&self, delta: f32) {
        let max = self.transcript_scroll.max_offset().y.as_f32();
        let y = clamp_scroll_px(self.transcript_scroll.offset().y.as_f32() + delta, max);
        self.transcript_scroll.set_offset(point(px(0.0), px(y)));
    }

    pub(super) fn swallow_mouse_down(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
    }

    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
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
        let delta = event.delta.pixel_delta(window.line_height()).y.as_f32();
        let next = scroll_after_delta(offset, max, delta);
        let bottom = at_bottom(next, max);
        self.model.auto_follow = bottom;
        self.model.scroll = if bottom {
            self.model.transcript_len()
        } else {
            self.transcript_scroll.top_item().min(self.model.transcript_len())
        };
        cx.notify();
    }
}
