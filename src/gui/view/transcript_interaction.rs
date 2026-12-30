use super::GuiView;
use gpui::{Context, MouseDownEvent, ScrollDelta, ScrollEvent, Window};
use gpui_base::ScrollbarHandle;
use gpui_component::scroll::Scrollbar;

pub fn clean_selected_text(text: &str) -> String {
    text.replace('\u{200b}', "")
}

#[derive(Clone)]
pub(super) struct TranscriptScrollbar(pub gpui::ListState);

impl ScrollbarHandle for TranscriptScrollbar {
    fn viewport_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.0.viewport_bounds()
    }

    fn offset(&self) -> gpui::Point<gpui::Pixels> {
        self.0.scroll_px_offset_for_scrollbar()
    }

    fn set_offset(&self, offset: gpui::Point<gpui::Pixels>) {
        self.0.set_offset_from_scrollbar(offset);
    }

    fn content_size(&self) -> gpui::Size<gpui::Pixels> {
        self.0.viewport_bounds().size + self.0.max_offset_for_scrollbar().into()
    }

    fn start_drag(&self) {
        self.0.scrollbar_drag_started();
    }

    fn end_drag(&self) {
        self.0.scrollbar_drag_ended();
    }
}

impl GuiView {
    pub(super) fn transcript_scrollbar(&self) -> Scrollbar {
        Scrollbar::vertical(&TranscriptScrollbar(self.model.transcript_list.clone()))
    }

    pub(super) fn sync_transcript(&mut self) {
        self.model.sync_transcript_list();
    }

    pub(super) fn swallow_mouse_down(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
    }

    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.help_open {
            return;
        }
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => p.y.as_f32(),
            ScrollDelta::Lines(p) => p.y * 20.0,
        };
        let lines = crate::gui::model::wheel_scroll_lines(dy);
        if lines != 0 {
            self.model.scroll_help(lines);
            self.apply_help_scroll();
            cx.notify();
        }
    }
}
