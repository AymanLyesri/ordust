use crate::gui::model::{hit_test, ClickTarget, KeyInput, TreeRow};
use gpui::{Context, MouseDownEvent, Window};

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

    pub(super) fn open_message_context_menu(
        &mut self,
        line_index: usize,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        if self.model.open_transcript_context_menu(line_index, x, y) {
            cx.notify();
        }
    }

    pub(super) fn on_aux_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.bounds().size;
        let w = size.width.as_f32();
        let h = size.height.as_f32();
        let x = event.position.x.as_f32();
        let y = event.position.y.as_f32();
        if self.model.context_menu.contains(x, y, w, h) {
            return;
        }
        self.model.close_context_menu();
        let target = hit_test(x, y, &self.geometry, &self.model.rows);
        let row = match target {
            ClickTarget::SidebarRow(index)
            | ClickTarget::AgentMenu(index)
            | ClickTarget::WorkspaceAddAgentButton(index) => Some(index),
            _ => None,
        };
        if let Some(index) = row {
            match self.model.rows.get(index) {
                Some(TreeRow::Workspace { .. }) => {
                    if self.model.open_workspace_context_menu(index, x, y) {
                        cx.notify();
                        return;
                    }
                }
                Some(TreeRow::Agent { .. }) => {
                    if self.model.open_agent_context_menu(index, x, y) {
                        cx.notify();
                        return;
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }
}
