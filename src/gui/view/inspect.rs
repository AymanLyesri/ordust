use super::GuiView;
use crate::gui::model::{footer_target, inspect_at, ClickTarget, InspectRequest, CARD_MARGIN, STATUS_HEIGHT};
use gpui::{ClipboardItem, Context, MouseButton, MouseDownEvent, Window};

impl GuiView {
    pub(super) fn on_inspect_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let x = event.position.x.as_f32();
        let y = event.position.y.as_f32();
        let size = window.bounds().size;
        let w = size.width.as_f32();
        let h = size.height.as_f32();
        let g = self.geometry;
        if event.button == MouseButton::Left
            && y >= g.footer_top && y < g.footer_top + STATUS_HEIGHT
            && footer_target(x) == ClickTarget::InspectButton
        {
            self.model.toggle_inspect();
            cx.notify();
            return;
        }
        let info = inspect_at(&InspectRequest {
            view: &self.model,
            geometry: &g,
            x,
            y,
            width: w,
            height: h,
            transcript_top: CARD_MARGIN + 1.0,
            transcript_scroll: -self.transcript_scroll.offset().y.as_f32(),
        });
        cx.write_to_clipboard(ClipboardItem::new_string(info.json));
        self.model.status_line = info.status;
        cx.notify();
    }
}
