use crate::gui::components::{button, ButtonKind};
use crate::gui::model::{
    diff_collapse_plan, is_markdown_line, is_right_aligned, line_needs_toggle, message_prefix, soft_break_long_tokens,
    tool_color, tool_preview, TranscriptKind,
    BASH_TOOL_BG, SOFT_BREAK_CAP, USER_BUBBLE_MAX_WIDTH,
};
use crate::gui::theme::{color, diff_color, palette, Colors, RADIUS_MD, SPACE_MD, SPACE_XS};
use crate::gui::view::GuiView;
use gpui::{div, prelude::*, px, Action as GpuiAction, AnyElement, InteractiveElement, MouseButton, MouseDownEvent};
use gpui_base::SelectableText;
use gpui_component::text::TextView;

#[derive(GpuiAction, Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[action(no_json)]
pub(crate) struct ToggleTranscriptLine(pub(crate) usize);

#[derive(GpuiAction, Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[action(no_json)]
pub(crate) struct OpenTranscriptMenu {
    pub(crate) index: usize,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(GpuiAction, Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[action(no_json)]
pub(crate) struct ToggleToolExpand(pub(crate) usize);

fn markdown_id(index: usize) -> String {
    format!("ordust-md-{}", index)
}

impl GuiView {
    pub(super) fn render_transcript_item(
        &self,
        index: usize,
        c: Colors,
        mono: gpui::SharedString,
        _cx: &mut gpui::App,
    ) -> AnyElement {
        let Some(lines) = self.model.active_lines() else {
            return div().into_any_element();
        };
        let (hidden, diff_toggles) = diff_collapse_plan(lines, &self.model.expanded_lines);
        if hidden.contains(&index) {
            return div().h(px(0.0)).into_any_element();
        }
        let line = &lines[index];
        let matches = if self.model.search_open { self.model.search_matches() } else { Vec::new() };
        let current_match = self.model.current_match();
        let is_tool = matches!(line.kind, TranscriptKind::ToolCall | TranscriptKind::ToolResult);
        let is_user = is_right_aligned(line.kind);
        let result_error = line.kind == TranscriptKind::ToolResult && line.text.starts_with("error:");
        let tool_name = line.text.split_whitespace().next().unwrap_or("");
        let (text_color, block_bg) = match line.kind {
            TranscriptKind::User => (c.fg, None),
            TranscriptKind::Assistant => (c.fg, None),
            TranscriptKind::Thinking => (c.muted, Some(c.tool_bg)),
            TranscriptKind::ToolCall => (
                tool_color(tool_name).map(color).unwrap_or(c.accent),
                Some(if tool_name == "bash" { color(BASH_TOOL_BG) } else { c.tool_bg }),
            ),
            TranscriptKind::ToolOutput => (c.muted, Some(c.tool_bg)),
            TranscriptKind::ToolResult => (if result_error { c.error } else { c.muted }, Some(c.tool_bg)),
            TranscriptKind::Notice => (c.muted, Some(c.tool_bg)),
            TranscriptKind::Error => (c.error, Some(c.tool_bg)),
            TranscriptKind::Diff(class) => (color(diff_color(palette(self.theme.mode), class)), None),
        };
        let expanded = self.model.is_tool_expanded(index);
        let (display, _) = if is_tool { tool_preview(&line.text, expanded) } else { (line.text.clone(), false) };
        let mut item = div().w_full().min_w(px(0.0)).overflow_hidden().text_sm().flex().flex_col().gap_1().cursor_text();
        if is_user {
            item = item.items_end();
            item = item.child(
                div().w_full().flex().justify_end().cursor_text()
                    .child(
                        div().max_w(px(USER_BUBBLE_MAX_WIDTH)).min_w(px(0.0))
                            .rounded(px(RADIUS_MD)).border_1().border_color(c.border).bg(c.user_bg)
                            .px(px(SPACE_MD)).py(px(SPACE_XS))
                            .font_family(mono.clone()).text_color(text_color).whitespace_normal().cursor_text()
                            .child(SelectableText::new(("transcript-text", index), soft_break_long_tokens(&display, SOFT_BREAK_CAP))
                                .document_order(index as u64)),
                    ),
            );
        } else if is_markdown_line(line.kind) {
            item = item.child(
                TextView::markdown(markdown_id(index), line.text.clone())
                    .selectable(true)
                    .w_full()
                    .min_w(px(0.0)),
            );
        } else {
            item = item.child(
                div().font_family(mono.clone()).text_color(text_color)
                    .whitespace_normal().cursor_text()
                    .child(SelectableText::new(("transcript-text", index),
                        soft_break_long_tokens(&format!("{}{}", message_prefix(line.kind), display), SOFT_BREAK_CAP))
                        .document_order(index as u64)),
            );
        }
        if line_needs_toggle(lines, index) {
            item.interactivity().on_click(move |_ev, window, cx| {
                if gpui_base::TextSelection::selected_text(window, cx).is_empty() {
                    window.dispatch_action(Box::new(ToggleTranscriptLine(index)), cx);
                }
            });
        }
        item = item.on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(OpenTranscriptMenu { index, x: ev.position.x.as_f32(), y: ev.position.y.as_f32() }), cx);
        });
        let matched = matches.contains(&index);
        if current_match == Some(index) {
            item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_current_bg);
        } else if matched {
            item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_bg);
        } else if let Some(bg) = block_bg {
            item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(bg);
        }
        item = item.mb(px(SPACE_XS));
        if let Some(&(_, key, omitted)) = diff_toggles.iter().find(|(at, ..)| *at == index) {
            let label = if omitted == 0 { "Show less".to_string() } else { format!("Show more ({} lines)", omitted) };
            item = item.child(
                div().px(px(SPACE_MD)).child(
                    button(format!("diff-toggle-{}", key), label, ButtonKind::Ghost, &c)
                        .h(px(18.0))
                        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            cx.stop_propagation();
                            window.dispatch_action(Box::new(ToggleToolExpand(key.clone())), cx);
                        }),
                ),
            );
        }
        item.into_any_element()
    }
}
