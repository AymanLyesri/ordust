use super::super::GuiView;
use crate::gui::components::{empty_state, pill, popover};
use crate::gui::model::{
    is_markdown_line, shorten, soft_break_long_tokens, TranscriptKind, SOFT_BREAK_CAP,
    TRANSCRIPT_LINE_HEIGHT, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH,
};
use crate::gui::theme::{RADIUS_MD, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Context, MouseButton, Window};
use gpui_component::{
    scroll::{ScrollableElement, Scrollbar},
    text::TextView,
    ActiveTheme,
};

fn markdown_id(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("ordust-md-{:016x}", hash)
}

impl GuiView {
    pub(super) fn render_transcript(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let viewport = self.transcript_viewport_lines(window);
        let total = self.model.transcript_len();
        let (start, lines) = self.model.transcript_window(viewport);
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().px(px(SPACE_MD - SPACE_XS)).py(px(SPACE_MD)).gap_2();
        if start > 0 {
            body = body.child(div().h(px(start as f32 * TRANSCRIPT_LINE_HEIGHT)).flex_shrink_0());
        }
        let banner = |text: String| {
            div()
                .w_full().min_w(px(0.0)).overflow_hidden().px(px(SPACE_MD)).py(px(SPACE_XS))
                .rounded(px(RADIUS_MD)).bg(c.tool_bg).text_sm().whitespace_normal()
                .font_family(mono.clone()).text_color(c.warn)
                .child(soft_break_long_tokens(&text, SOFT_BREAK_CAP))
        };
        if let Some(question) = self.model.selected_agent().and_then(|a| a.pending_question.clone()) {
            body = body.child(banner(format!("needs you  {}", shorten(&question.replace(['\r', '\n'], " "), 400))));
        }
        if let Some(prompt) = self.model.workspace_remove_prompt() {
            body = body.child(banner(prompt));
        }
        if let Some(approval) = self.model.selected_agent().and_then(|a| a.pending_approval.clone()) {
            body = body.child(banner(format!("Approve {} {}? y/n", approval.tool,
                shorten(&approval.summary.replace(['\r', '\n'], " "), 300))));
        }
        if lines.is_empty() {
            body = body.child(empty_state("No messages yet. Press w or + to add a workspace, then Enter to send a prompt.", &c));
        }
        let selection = self.model.selection_range();
        let matches = if self.model.search_open { self.model.search_matches() } else { Vec::new() };
        let current_match = self.model.current_match();
        for (i, line) in lines.iter().enumerate() {
            let index = start + i;
            let (prefix, text_color, block_bg) = match line.kind {
                TranscriptKind::User => ("you  ", c.fg, Some(c.user_bg)),
                TranscriptKind::Assistant => ("", c.fg, None),
                TranscriptKind::ToolCall => ("tool ", c.accent, Some(c.tool_bg)),
                TranscriptKind::ToolResult => ("result ", c.muted, Some(c.tool_bg)),
                TranscriptKind::Notice => ("notice ", c.muted, Some(c.tool_bg)),
                TranscriptKind::Error => ("error ", c.error, Some(c.tool_bg)),
            };
            let mut item = div().w_full().min_w(px(0.0)).overflow_hidden().text_sm();
            if is_markdown_line(line.kind) {
                item = item.child(
                    TextView::markdown(markdown_id(&line.text), line.text.clone())
                        .selectable(false)
                        .w_full()
                        .min_w(px(0.0)),
                );
            } else {
                item = item.font_family(mono.clone()).text_color(text_color)
                    .whitespace_normal()
                    .child(soft_break_long_tokens(&format!("{}{}", prefix, line.text), SOFT_BREAK_CAP));
            }
            let selected = selection.is_some_and(|(a, b)| index >= a && index <= b);
            let matched = matches.contains(&index);
            if selected {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.selection_bg);
            } else if current_match == Some(index) {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_current_bg);
            } else if matched {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(c.match_bg);
            } else if let Some(bg) = block_bg {
                item = item.px(px(SPACE_MD)).py(px(SPACE_XS)).rounded(px(RADIUS_MD)).bg(bg);
            }
            body = body.child(item);
        }
        let below = total.saturating_sub(start + lines.len());
        if below > 0 {
            body = body.child(div().h(px(below as f32 * TRANSCRIPT_LINE_HEIGHT)).flex_shrink_0());
        }
        div()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .w_full()
            .relative()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::on_transcript_mouse_down))
            .on_mouse_move(cx.listener(GuiView::on_transcript_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(GuiView::on_transcript_mouse_up))
            .child(
                div()
                    .size_full()
                    .min_w(px(0.0))
                    .id("transcript-scroll")
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .on_scroll(cx.listener(GuiView::on_scroll))
                    .child(body),
            )
            .child(Scrollbar::vertical(&self.transcript_scroll))
    }

    pub(super) fn render_search_bar(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        div()
            .h(px(28.0))
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px(px(SPACE_MD + SPACE_XS))
            .overflow_hidden()
            .border_t_1()
            .border_color(c.border)
            .bg(c.tool_bg)
            .text_xs()
            .text_color(c.warn)
            .child(div().flex_1().min_w(px(0.0)).truncate()
                .child(format!("search: {} [{}]", shorten(&self.model.search_query, 120), self.model.search_status())))
            .child(div().flex_shrink_0().child("Enter/n next · Shift+Enter/p prev · Esc close"))
    }

    pub(super) fn render_slash_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let items = self.model.slash_items();
        let selected = self.model.slash_selected;
        let mut col = popover(SLASH_WIDTH, &c);
        for (i, cmd) in items.iter().enumerate() {
            let active = i == selected;
            col = col.child(
                div().h(px(SLASH_ROW_HEIGHT)).flex_shrink_0().w_full().min_w(px(0.0)).flex()
                    .items_center().gap_3().px(px(SPACE_MD)).overflow_hidden()
                    .bg(if active { c.selected } else { c.card_bg })
                    .child(div().w(px(82.0)).flex_shrink_0().font_family(mono.clone()).text_sm()
                        .text_color(if active { c.accent } else { c.fg }).child(cmd.name))
                    .child(div().flex_1().min_w(px(0.0)).truncate().text_xs()
                        .text_color(c.muted).child(cmd.description)),
            );
        }
        div().w_full().min_w(px(0.0)).flex_shrink_0().flex().pl(px(SLASH_LEFT)).pb(px(SLASH_PAD)).child(col)
    }

    pub(super) fn render_model_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let items = self.model.model_picker_items();
        let selected = self.model.model_picker_selected;
        let name = self.model.selected_agent().map(|a| a.name.clone()).unwrap_or_default();
        let mut col = div().w_full().min_w(px(0.0)).flex().flex_col()
            .px(px(SPACE_MD + SPACE_XS)).py(px(SPACE_MD)).gap_2();
        col = col.child(
            div().text_xs().text_color(c.muted)
                .child(format!("Models — {}   (type to filter, Up/Down select, Enter choose, Esc close)", name)),
        );
        let query_text = if self.model.model_picker_query.is_empty() {
            "Search models…".to_string()
        } else {
            format!("{}▏", self.model.model_picker_query)
        };
        col = col.child(
            div().w_full().min_w(px(0.0)).px(px(SPACE_MD)).py(px(SPACE_SM)).rounded(px(RADIUS_MD)).bg(c.tool_bg)
                .text_sm().text_color(if self.model.model_picker_query.is_empty() { c.muted } else { c.fg })
                .child(query_text),
        );
        if items.is_empty() {
            col = col.child(empty_state("no matching models", &c));
        }
        for (i, choice) in items.iter().enumerate() {
            let active = i == selected;
            let badge_tone = if choice.primary { "accent" } else { "muted" };
            let row = div()
                .id(format!("model-choice-{}", i))
                .w_full().min_w(px(0.0)).flex().items_center().justify_between().gap_3()
                .px(px(SPACE_MD)).py(px(SPACE_SM)).rounded(px(RADIUS_MD))
                .bg(if active { c.selected } else { c.tool_bg })
                .hover(move |s| s.bg(if active { c.selected } else { c.hover }))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    cx.stop_propagation();
                    let action = this.model.model_picker_choose(i);
                    this.perform(action, window, cx);
                }))
                .child(div().min_w(px(0.0)).truncate().font_family(mono.clone()).text_sm()
                    .text_color(if active { c.accent } else { c.fg })
                    .child(format!("{}{}", if active { "▸ " } else { "  " }, choice.label())))
                .child(pill(choice.badge(), badge_tone, &c));
            col = col.child(row);
        }
        div().flex_1().min_h(px(0.0)).min_w(px(0.0)).overflow_y_scrollbar().child(col)
    }

    pub(super) fn render_history_overlay(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mut col = div().w_full().min_w(px(0.0)).flex().flex_col().px(px(SPACE_MD + SPACE_XS)).py(px(SPACE_MD)).gap_2();
        let name = self.model.selected_agent().map(|a| a.name.clone()).unwrap_or_default();
        col = col.child(
            div().text_xs().text_color(c.warn)
                .child(format!("Sessions — {}   (Up/Down select, Enter load, Esc close)", name)),
        );
        for (i, session) in self.model.history_sessions.iter().enumerate() {
            let active = i == self.model.history_selected;
            col = col.child(
                div().w_full().min_w(px(0.0)).px(px(SPACE_MD)).py(px(SPACE_SM)).rounded(px(RADIUS_MD))
                    .bg(if active { c.selected } else { c.tool_bg })
                    .truncate().text_sm().text_color(if active { c.accent } else { c.fg })
                    .child(format!("{}{}  {} msgs  {}",
                        if active { "▸ " } else { "  " },
                        session.name, session.messages, session.preview)),
            );
        }
        div().flex_1().min_h(px(0.0)).overflow_y_scrollbar().child(col)
    }
}
