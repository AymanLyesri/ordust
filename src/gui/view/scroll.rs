use super::super::model::TRANSCRIPT_LINE_HEIGHT;
use super::{CARD_HEADER_HEIGHT, CARD_MARGIN};
use gpui::{point, px, Window};

impl super::GuiView {
    pub(super) fn apply_scroll_offset(&self) {
        if self.model.auto_follow {
            self.transcript_scroll.scroll_to_bottom();
            return;
        }
        let max_y = self.transcript_scroll.max_offset().y;
        let lines = self.model.scroll as f32 * 18.0;
        let y = (-px(lines)).max(-max_y).min(px(0.0));
        self.transcript_scroll.set_offset(point(px(0.0), y));
    }

    pub(super) fn transcript_y(&self, y: f32) -> f32 {
        y - (CARD_MARGIN + CARD_HEADER_HEIGHT + 12.0)
    }

    pub(super) fn transcript_viewport_lines(&self, window: &Window) -> usize {
        let available = window.bounds().size.height.as_f32()
            - CARD_MARGIN * 2.0 - CARD_HEADER_HEIGHT - self.model.input_row_height() - super::STATUS_HEIGHT - 40.0;
        ((available / TRANSCRIPT_LINE_HEIGHT).ceil() as usize).max(1)
    }

    pub(super) fn visible_line_at(&self, y: f32, window: &Window) -> Option<usize> {
        self.model.visible_line_at_y(
            self.transcript_y(y),
            TRANSCRIPT_LINE_HEIGHT,
            self.transcript_viewport_lines(window),
        )
    }
}
