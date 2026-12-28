use super::super::GuiView;
use crate::gui::components::{badge, button, empty_state, key_hint, panel, pill, popover, section_label, ButtonKind};
use crate::gui::model::{
    diff_collapse_plan, empty_state_hints, empty_state_rows, is_destructive_command, is_markdown_line, is_right_aligned, message_prefix, shorten,
    soft_break_long_tokens, tool_needs_toggle, tool_preview, Action, TranscriptKind,
    SOFT_BREAK_CAP, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH, USER_BUBBLE_MAX_WIDTH,
};
use crate::gui::theme::{color, diff_color, palette, Colors, RADIUS_MD, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Context, MouseButton, MouseDownEvent, MouseMoveEvent, Window};
use gpui_component::{
    scroll::{ScrollableElement, Scrollbar},
    text::TextView,
    ActiveTheme, StyledExt as _,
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
    pub(super) fn render_transcript(&self, _window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let lines = self.model.transcript_lines();
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().px(px(SPACE_MD - SPACE_XS)).py(px(SPACE_MD)).gap_2();
        let banner = |text: String| {
            div()
                .w_full().min_w(px(0.0)).overflow_hidden().px(px(SPACE_MD)).py(px(SPACE_XS))
                .rounded(px(RADIUS_MD)).border_1().border_color(c.border).bg(c.tool_bg).text_sm()
                .whitespace_normal().font_family(mono.clone()).text_color(c.warn)
                .child(soft_break_long_tokens(&text, SOFT_BREAK_CAP))
        };
        if let Some(question) = self.model.selected_agent().and_then(|a| a.pending_question.clone()) {
            let label = if self.model.input.trim().is_empty() { "Answer below" } else { "Submit answer" };
            body = body.child(
                div().w_full().min_w(px(0.0)).flex().flex_col().gap_2().px(px(SPACE_MD)).py(px(SPACE_SM))
                    .rounded(px(RADIUS_MD)).border_1().border_color(c.warn).bg(c.tool_bg)
                    .child(div().text_xs().text_color(c.warn).child("needs you"))
                    .child(div().text_sm().whitespace_normal().font_family(mono.clone()).text_color(c.warn)
                        .child(soft_break_long_tokens(&shorten(&question.replace(['\r', '\n'], " "), 400), SOFT_BREAK_CAP)))
                    .child(
                        div().flex().items_center().gap_2()
                            .child(button("answer-card-btn", label, ButtonKind::Primary, &c)
                                .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    let action = this.model.answer_button();
                                    this.perform(action, window, cx);
                                })))
                            .child(div().text_xs().text_color(c.muted).child("type in the input below; Enter submits")),
                    ),
            );
        }
        if let Some(prompt) = self.model.workspace_remove_prompt() {
            body = body.child(banner(prompt));
        }
        if let Some(approval) = self.model.selected_agent().and_then(|a| a.pending_approval.clone()) {
            let destructive = is_destructive_command(&approval.tool, &approval.summary);
            let card_border = if destructive { c.error } else { c.warn };
            let text_color = if destructive { c.error } else { c.warn };
            body = body.child(
                div().w_full().min_w(px(0.0)).flex().flex_col().gap_2().px(px(SPACE_MD)).py(px(SPACE_SM))
                    .rounded(px(RADIUS_MD)).border_1().border_color(card_border).bg(c.tool_bg)
                    .child(
                        div().flex().items_center().gap_2()
                            .child(pill(if destructive { "destructive" } else { "approval" },
                                if destructive { "error" } else { "warn" }, &c))
                            .child(div().font_family(mono.clone()).text_xs().text_color(c.fg).child(approval.tool.clone())),
                    )
                    .child(div().font_family(mono.clone()).text_sm().whitespace_normal().text_color(text_color)
                        .child(soft_break_long_tokens(&shorten(&approval.summary.replace(['\r', '\n'], " "), 300), SOFT_BREAK_CAP)))
                    .child(
                        div().flex().items_center().gap_2()
                            .child(button("approve-card-btn", "Approve (y)", ButtonKind::Primary, &c)
                                .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    let action = this.model.approval_decision(true);
                                    this.perform(action, window, cx);
                                })))
                            .child(button("deny-card-btn", "Deny (n)", ButtonKind::Danger, &c)
                                .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    let action = this.model.approval_decision(false);
                                    this.perform(action, window, cx);
                                })))
                            .child(div().text_xs().text_color(c.muted).child("y / n also work")),
                    ),
            );
        }
        if lines.is_empty() {
            body = body.child(self.empty_state_panel(&c, &mono));
        }
        let selection = self.model.selection_range();
        let matches = if self.model.search_open { self.model.search_matches() } else { Vec::new() };
        let current_match = self.model.current_match();
        let (hidden, diff_toggles) = diff_collapse_plan(&lines, &self.model.expanded_lines);
        for (index, line) in lines.iter().enumerate() {
            if hidden.contains(&index) {
                continue;
            }
            let is_tool = matches!(line.kind, TranscriptKind::ToolCall | TranscriptKind::ToolResult);
            let is_user = is_right_aligned(line.kind);
            let result_error = line.kind == TranscriptKind::ToolResult && line.text.starts_with("error:");
            let (text_color, block_bg) = match line.kind {
                TranscriptKind::User => (c.fg, None),
                TranscriptKind::Assistant => (c.fg, None),
                TranscriptKind::ToolCall => (c.accent, Some(c.tool_bg)),
                TranscriptKind::ToolResult => (if result_error { c.error } else { c.muted }, Some(c.tool_bg)),
                TranscriptKind::Notice => (c.muted, Some(c.tool_bg)),
                TranscriptKind::Error => (c.error, Some(c.tool_bg)),
                TranscriptKind::Diff(class) => (color(diff_color(palette(self.theme.mode), class)), None),
            };
            let expanded = self.model.is_tool_expanded(index);
            let (display, _) = if is_tool { tool_preview(&line.text, expanded) } else { (line.text.clone(), false) };
            let toggle_needed = is_tool && tool_needs_toggle(&line.text);
            let mut item = div().w_full().min_w(px(0.0)).overflow_hidden().text_sm().flex().flex_col().gap_1();
            if is_user {
                item = item.items_end().on_mouse_down(MouseButton::Left, cx.listener(move |this, _ev, _window, cx| {
                    cx.stop_propagation();
                    this.click_transcript_line(index, cx);
                })).on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                    if ev.dragging() {
                        this.drag_over_line(index, cx);
                    }
                }));
                item = item.child(
                    div().w_full().flex().justify_end()
                        .child(
                            div().max_w(px(USER_BUBBLE_MAX_WIDTH)).min_w(px(0.0))
                                .rounded(px(RADIUS_MD)).border_1().border_color(c.border).bg(c.user_bg)
                                .px(px(SPACE_MD)).py(px(SPACE_XS))
                                .font_family(mono.clone()).text_color(text_color).whitespace_normal()
                                .child(soft_break_long_tokens(&display, SOFT_BREAK_CAP)),
                        ),
                );
            } else if is_markdown_line(line.kind) {
                item = item.child(
                    TextView::markdown(markdown_id(&line.text), line.text.clone())
                        .selectable(false)
                        .w_full()
                        .min_w(px(0.0)),
                );
            } else {
                item = item.child(
                    div().font_family(mono.clone()).text_color(text_color)
                        .whitespace_normal()
                        .child(soft_break_long_tokens(&format!("{}{}", message_prefix(line.kind), display), SOFT_BREAK_CAP)),
                );
            }
            if !is_user {
                item = item
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _ev, _window, cx| {
                        cx.stop_propagation();
                        this.click_transcript_line(index, cx);
                    }))
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                        if ev.dragging() {
                            this.drag_over_line(index, cx);
                        }
                    }));
            }
            item = item.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_message_context_menu(index, ev.position.x.as_f32(), ev.position.y.as_f32(), cx);
            }));
            if is_tool {
                let mut actions = div().flex().items_center().gap_2().px(px(SPACE_XS));
                if toggle_needed {
                    actions = actions.child(
                        button(format!("tool-toggle-{}", index), if expanded { "Show less" } else { "Show more" }, ButtonKind::Ghost, &c)
                            .h(px(18.0))
                            .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.model.toggle_tool_expand(index);
                                cx.notify();
                            })),
                    );
                }
                let raw = line.text.clone();
                actions = actions.child(
                    button(format!("tool-copy-{}", index), "Copy", ButtonKind::Ghost, &c)
                        .h(px(18.0))
                        .on_mouse_down(MouseButton::Left, cx.listener(GuiView::swallow_mouse_down))
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            cx.stop_propagation();
                            this.perform(Action::CopyText(raw.clone()), window, cx);
                        })),
                );
                item = item.child(actions);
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

    fn empty_state_panel(&self, c: &Colors, mono: &gpui::SharedString) -> gpui::Div {
        let mut info = div().flex().flex_col().gap_1();
        for (key, value) in empty_state_rows(&self.model) {
            info = info.child(
                div().flex().items_start().gap_3()
                    .child(div().w(px(88.0)).flex_shrink_0().font_family(mono.clone())
                        .text_xs().text_color(c.muted).child(key))
                    .child(div().flex_1().min_w(px(0.0)).font_family(mono.clone())
                        .text_xs().text_color(c.fg).whitespace_normal()
                        .child(soft_break_long_tokens(&value, SOFT_BREAK_CAP))),
            );
        }
        let mut left = div().w(px(280.0)).flex_shrink_0().min_w(px(0.0)).flex().flex_col().gap_1();
        let mut right = div().w(px(280.0)).flex_shrink_0().min_w(px(0.0)).flex().flex_col().gap_1();
        for (i, (key, label)) in empty_state_hints().iter().enumerate() {
            let hint = key_hint(*key, *label, c);
            if i % 2 == 0 { left = left.child(hint); } else { right = right.child(hint); }
        }
        panel(c)
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_3()
            .px(px(SPACE_LG))
            .py(px(SPACE_LG))
            .child(
                div().flex().items_center().gap_2()
                    .child(badge("ordust", c.fg, c.card_bg).border_1().border_color(c.border))
                    .child(div().text_base().font_semibold().text_color(c.fg).child("No messages yet"))
                    .child(div().text_xs().text_color(c.muted).child("active configuration · type below and press Enter")),
            )
            .child(info)
            .child(
                div().border_t_1().border_color(c.border).pt(px(SPACE_SM)).flex().flex_col().gap_1()
                    .child(section_label("SHORTCUTS", c))
                    .child(div().flex().flex_row().gap_4().child(left).child(right)),
            )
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

    pub(super) fn render_mention_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let items = self.model.mention_items();
        let selected = self.model.mention_selected;
        let mut col = popover(SLASH_WIDTH, &c);
        for (i, item) in items.iter().enumerate() {
            let active = i == selected;
            let (glyph, label) = match item {
                crate::gui::model::MentionItem::File(path) => ("@", path.clone()),
                crate::gui::model::MentionItem::Agent { label } => ("◆", format!("agent: {}", label)),
            };
            col = col.child(
                div().h(px(crate::gui::model::MENTION_ROW_HEIGHT)).flex_shrink_0().w_full().min_w(px(0.0))
                    .flex().items_center().gap_3().px(px(SPACE_MD)).overflow_hidden()
                    .bg(if active { c.selected } else { c.card_bg })
                    .child(div().w(px(14.0)).flex_shrink_0().text_color(if active { c.accent } else { c.muted }).child(glyph))
                    .child(div().flex_1().min_w(px(0.0)).truncate().font_family(mono.clone())
                        .text_sm().text_color(if active { c.fg } else { c.muted }).child(label)),
            );
        }
        col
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
        let visible = self.model.history_visible();
        let header = if self.model.history_rename.is_some() {
            format!("Rename session — {}   (Enter save, Esc cancel)", self.model.input)
        } else if self.model.history_search {
            format!("Search sessions — {}▏  ({} match, Enter/Esc close)", self.model.history_query, visible.len())
        } else {
            format!("Sessions — {}   (Up/Down select, Enter load, / search, d delete, r rename, e export, Esc close)", name)
        };
        col = col.child(div().text_xs().text_color(c.warn).child(header));
        if visible.is_empty() {
            col = col.child(empty_state("no matching sessions", &c));
        }
        for (i, session) in visible.iter().enumerate() {
            let active = i == self.model.history_selected;
            let current = self.model.history_is_current(&session.file);
            let meta = crate::gui::model::session_metadata(&session.file);
            let title = format!("{}{}{}  {} msgs  {}", if active { "▸ " } else { "  " },
                if current { "● " } else { "" }, session.name, session.messages, meta);
            let mut tag = String::new();
            if current { tag.push_str("current"); }
            let row = div().w_full().min_w(px(0.0)).flex().flex_col().gap_1()
                .px(px(SPACE_MD)).py(px(SPACE_SM)).rounded(px(RADIUS_MD))
                .bg(if active { c.selected } else { c.tool_bg })
                .child(div().flex().items_center().gap_2().min_w(px(0.0)).overflow_hidden()
                    .child(div().flex_1().min_w(px(0.0)).truncate().text_sm()
                        .text_color(if active { c.accent } else { c.fg }).child(title))
                    .child(div().flex_shrink_0().text_xs().text_color(c.muted).child(tag)))
                .child(div().text_xs().text_color(c.muted).truncate()
                    .child(shorten(&session.preview, 140)));
            col = col.child(row);
        }
        div().flex_1().min_h(px(0.0)).overflow_y_scrollbar().child(col)
    }
}
