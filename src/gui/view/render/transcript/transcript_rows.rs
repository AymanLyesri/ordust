use crate::gui::components::{button, ButtonKind};
use crate::gui::model::{
    diff_collapse_plan, is_markdown_line, is_right_aligned, line_needs_toggle, message_prefix, soft_break_long_tokens,
    tool_color, tool_preview, TranscriptKind, TranscriptLine,
    BASH_TOOL_BG, SOFT_BREAK_CAP, TRANSCRIPT_ROW_GAP, USER_BUBBLE_MAX_WIDTH,
};
use crate::gui::theme::{color, diff_color, palette, Colors, RADIUS_MD, SPACE_MD, SPACE_XS};
use crate::gui::view::GuiView;
use gpui::{div, prelude::*, px, Context, InteractiveElement, MouseButton, MouseDownEvent};
use gpui_base::SelectableText;
use gpui_component::text::TextView;

fn markdown_id(index: usize) -> String {
    format!("ordust-md-{}", index)
}

impl GuiView {
    pub(super) fn render_transcript_rows(
        &self,
        lines: &[TranscriptLine],
        start: usize,
        end: usize,
        top_pad: f32,
        bottom_pad: f32,
        c: Colors,
        mono: gpui::SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().px(px(SPACE_MD - SPACE_XS)).py(px(SPACE_MD));
        if top_pad > 0.0 {
            body = body.child(div().h(px(top_pad)).w_full().flex_shrink_0());
        }
        let matches = if self.model.search_open { self.model.search_matches() } else { Vec::new() };
        let current_match = self.model.current_match();
        let (hidden, diff_toggles) = diff_collapse_plan(lines, &self.model.expanded_lines);
        for index in start..end {
            let line = &lines[index];
            if hidden.contains(&index) {
                continue;
            }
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
                item.interactivity().on_click(cx.listener(move |this, _ev, window, cx| {
                    if gpui_base::TextSelection::selected_text(window, cx).is_empty() {
                        this.model.toggle_line_expand(index);
                        cx.notify();
                    }
                }));
            }
            item = item.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_message_context_menu(index, ev.position.x.as_f32(), ev.position.y.as_f32(), cx);
            }));
            let matched = matches.contains(&index);
            if current_match == Some(index) {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_current_bg);
            } else if matched {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_bg);
            } else if let Some(bg) = block_bg {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(bg);
            }
            body = body.child(item.mb(px(TRANSCRIPT_ROW_GAP)));
            if let Some(&(_, key, omitted)) = diff_toggles.iter().find(|(at, ..)| *at == index) {
                let label = if omitted == 0 { "Show less".to_string() } else { format!("Show more ({} lines)", omitted) };
                body = body.child(
                    div().px(px(SPACE_MD)).child(
                        button(format!("diff-toggle-{}", key), label, ButtonKind::Ghost, &c)
                            .h(px(18.0))
                            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.model.toggle_tool_expand(key);
                                cx.notify();
                            })),
                    ),
                );
            }
        }
        if bottom_pad > 0.0 {
            body = body.child(div().h(px(bottom_pad)).w_full().flex_shrink_0());
        }
        body
    }
}
