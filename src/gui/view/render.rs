use super::{
    color, status_color, ACCENT, ARROW_WIDTH, BG, BORDER, CARD_BG, CARD_HEADER_HEIGHT, CARD_MARGIN,
    DONE, ERROR, FG, HEADER_HEIGHT, INPUT_HEIGHT, MUTED, ROW_HEIGHT, SELECTED, SIDEBAR_BG,
    SIDEBAR_WIDTH, STATUS_HEIGHT, TOOL_BG, USER_BG, WORKING,
};
use crate::gui::model::{
    compact_path, format_tree_row_at, is_markdown_line, shorten, soft_break_long_tokens,
    status_bar_parts, status_glyph_at, tree_detail_line, verify_badge, Action, AGENT_ROW_HEIGHT,
    LayoutGeometry, TranscriptKind, TreeRow, TRANSCRIPT_LINE_HEIGHT, SOFT_BREAK_CAP,
    WORKSPACE_REMOVE_WIDTH, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH,
};
use gpui::{div, prelude::*, px, Context, MouseButton, Render, Window};
use gpui_component::{
    input::Input,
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

impl super::GuiView {
    fn workspace_dot_color(&self, ws_id: &str) -> gpui::Hsla {
        let statuses: Vec<&str> = self.model.state.agents.iter()
            .filter(|a| a.workspace == ws_id).map(|a| a.status.as_str()).collect();
        if statuses.contains(&"error") {
            color(ERROR)
        } else if statuses.contains(&"working") || statuses.contains(&"blocked") {
            color(WORKING)
        } else if statuses.contains(&"idle") {
            color(MUTED)
        } else {
            color(DONE)
        }
    }

    fn badge_color(level: &str) -> gpui::Hsla {
        match level {
            "done" => color(DONE),
            "error" => color(ERROR),
            "working" => color(WORKING),
            _ => color(MUTED),
        }
    }

    fn workspace_attention(&self, ws_id: &str) -> Option<&'static str> {
        let has_error = self.model.state.agents.iter()
            .any(|a| a.workspace == ws_id && a.status == "error");
        if has_error { Some("error") } else { None }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .w(px(SIDEBAR_WIDTH))
            .min_w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(color(SIDEBAR_BG))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .text_xs()
                    .font_semibold()
                    .text_color(color(MUTED))
                    .child("Workspaces")
                    .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                        .rounded_md().bg(color(SELECTED)).text_color(color(FG)).child("+")),
            );
        for (i, row) in self.model.rows.iter().enumerate() {
            let bg = if i == self.model.selected { color(SELECTED) } else { color(SIDEBAR_BG) };
            let row_el = match row {
                TreeRow::Workspace { workspace, collapsed, agent_count } => {
                    let badge = self.workspace_attention(&workspace.id);
                    let mut el = div()
                        .h(px(ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .mx_1()
                        .rounded_md()
                        .bg(bg)
                        .child(div().w(px(ARROW_WIDTH - 8.0)).text_color(color(MUTED))
                            .child(if *collapsed { "▸" } else { "▾" }))
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full()
                            .bg(self.workspace_dot_color(&workspace.id)))
                        .child(div().flex_1().overflow_hidden().text_ellipsis()
                            .text_sm().text_color(color(FG))
                            .child(format!("{}  {}", workspace.name, compact_path(&workspace.path, 22))))
                        .child(div().text_xs().text_color(color(MUTED)).child(format!("{}", agent_count)));
                    if let Some(verify) = workspace.verify.as_ref() {
                        let (verify_text, verify_level) = verify_badge(Some(verify));
                        el = el.child(div().px_1().rounded_sm().bg(color(TOOL_BG))
                            .text_color(Self::badge_color(verify_level))
                            .text_xs().child(verify_text));
                    }
                    if let Some(text) = badge {
                        el = el.child(div().px_1().rounded_sm()
                            .bg(color(ERROR))
                            .text_color(color(BG)).text_xs().child(text));
                    }
                    let armed = self.model.armed_workspace_remove.as_deref() == Some(workspace.id.as_str());
                    el.child(div().w(px(WORKSPACE_REMOVE_WIDTH)).h(px(20.0)).flex_shrink_0()
                        .flex().items_center().justify_center().rounded_sm()
                        .bg(if armed { color(ERROR) } else { color(TOOL_BG) })
                        .text_color(if armed { color(BG) } else { color(MUTED) })
                        .text_xs().child("−"))
                }
                TreeRow::Agent { agent, .. } => {
                    let queued = self.model.queued.get(&agent.id).copied().unwrap_or(0);
                    let mono = cx.theme().mono_font_family.clone();
                    div()
                        .h(px(AGENT_ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .px_2()
                        .mx_1()
                        .rounded_md()
                        .bg(bg)
                        .child(div().font_family(mono.clone())
                            .text_xs().text_color(status_color(&agent.status))
                            .overflow_hidden().text_ellipsis().whitespace_nowrap()
                            .child(format_tree_row_at(row, queued, self.model.spinner_tick)))
                        .child(div().font_family(mono)
                            .text_xs().text_color(color(MUTED))
                            .overflow_hidden().text_ellipsis().whitespace_nowrap()
                            .child(tree_detail_line(row).unwrap_or_default()))
                }
                TreeRow::Gap => div().h(px(ROW_HEIGHT)).flex_shrink_0(),
            };
            col = col.child(row_el);
        }
        col.id("sidebar-rows").overflow_y_scroll()
    }

    fn render_transcript(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let mono = cx.theme().mono_font_family.clone();
        let viewport = self.transcript_viewport_lines(window);
        let total = self.model.transcript_len();
        let (start, lines) = self.model.transcript_window(viewport);
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().px_4().py_3().gap_2();
        if start > 0 {
            body = body.child(div().h(px(start as f32 * TRANSCRIPT_LINE_HEIGHT)).flex_shrink_0());
        }
        if let Some(question) = self.model.selected_agent().and_then(|a| a.pending_question.clone()) {
            body = body.child(
                div().w_full().min_w(px(0.0)).overflow_hidden().px_3().py_1().rounded_md().bg(color(TOOL_BG))
                    .text_sm().whitespace_normal().font_family(mono.clone())
                    .text_color(color(WORKING))
                    .child(soft_break_long_tokens(&format!("needs you  {}", shorten(&question.replace(['\r', '\n'], " "), 400)), SOFT_BREAK_CAP)),
            );
        }
        if let Some(prompt) = self.model.workspace_remove_prompt() {
            body = body.child(
                div().w_full().min_w(px(0.0)).overflow_hidden().px_3().py_1().rounded_md().bg(color(TOOL_BG))
                    .text_sm().whitespace_normal().font_family(mono.clone())
                    .text_color(color(WORKING))
                    .child(soft_break_long_tokens(&prompt, SOFT_BREAK_CAP)),
            );
        }
        if let Some(approval) = self.model.selected_agent().and_then(|a| a.pending_approval.clone()) {
            body = body.child(
                div().w_full().min_w(px(0.0)).overflow_hidden().px_3().py_1().rounded_md().bg(color(TOOL_BG))
                    .text_sm().whitespace_normal().font_family(mono.clone())
                    .text_color(color(WORKING))
                    .child(soft_break_long_tokens(&format!("Approve {} {}? y/n", approval.tool,
                        shorten(&approval.summary.replace(['\r', '\n'], " "), 300)), SOFT_BREAK_CAP)),
            );
        }
        if lines.is_empty() {
            body = body.child(
                div().text_color(color(MUTED)).text_sm().font_family(mono.clone())
                    .child("No messages yet. Press w or + to add a workspace, then Enter to send a prompt."),
            );
        }
        let selection = self.model.selection_range();
        let matches = if self.model.search_open { self.model.search_matches() } else { Vec::new() };
        let current_match = self.model.current_match();
        for (i, line) in lines.iter().enumerate() {
            let index = start + i;
            let (prefix, text_color, block_bg) = match line.kind {
                TranscriptKind::User => ("you  ", color(FG), Some(color(USER_BG))),
                TranscriptKind::Assistant => ("", color(FG), None),
                TranscriptKind::ToolCall => ("tool ", color(ACCENT), Some(color(TOOL_BG))),
                TranscriptKind::ToolResult => ("result ", color(MUTED), Some(color(TOOL_BG))),
                TranscriptKind::Notice => ("notice ", color(MUTED), Some(color(TOOL_BG))),
                TranscriptKind::Error => ("error ", color(ERROR), Some(color(TOOL_BG))),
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
                item = item.px_3().py_1().rounded_md().bg(color(0x2c3c52));
            } else if current_match == Some(index) {
                item = item.px_3().py_1().rounded_md().bg(color(0x554321));
            } else if matched {
                item = item.px_3().py_1().rounded_md().bg(color(0x3c301c));
            } else if let Some(bg) = block_bg {
                item = item.px_3().py_1().rounded_md().bg(bg);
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
            .on_mouse_down(MouseButton::Left, cx.listener(super::GuiView::on_transcript_mouse_down))
            .on_mouse_move(cx.listener(super::GuiView::on_transcript_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(super::GuiView::on_transcript_mouse_up))
            .child(
                div()
                    .size_full()
                    .min_w(px(0.0))
                    .id("transcript-scroll")
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .on_scroll(cx.listener(super::GuiView::on_scroll))
                    .child(body),
            )
            .child(Scrollbar::vertical(&self.transcript_scroll))
    }

    fn render_search_bar(&self) -> gpui::Div {
        div()
            .h(px(28.0))
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .overflow_hidden()
            .border_t_1()
            .border_color(color(BORDER))
            .bg(color(TOOL_BG))
            .text_xs()
            .text_color(color(WORKING))
            .child(div().flex_1().min_w(px(0.0)).truncate()
                .child(format!("search: {} [{}]", shorten(&self.model.search_query, 120), self.model.search_status())))
            .child(div().flex_shrink_0().child("Enter/n next · Shift+Enter/p prev · Esc close"))
    }

    fn render_slash_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let items = self.model.slash_items();
        let selected = self.model.slash_selected;
        let mut col = div().w(px(SLASH_WIDTH)).min_w(px(0.0)).rounded_md().border_1()
            .border_color(color(BORDER)).bg(color(TOOL_BG)).overflow_hidden().flex().flex_col()
            .py(px(SLASH_PAD));
        for (i, cmd) in items.iter().enumerate() {
            let active = i == selected;
            col = col.child(
                div().h(px(SLASH_ROW_HEIGHT)).flex_shrink_0().w_full().min_w(px(0.0)).flex()
                    .items_center().gap_3().px_3().overflow_hidden()
                    .bg(if active { color(SELECTED) } else { color(TOOL_BG) })
                    .child(div().w(px(82.0)).flex_shrink_0().font_family(mono.clone()).text_sm()
                        .text_color(if active { color(ACCENT) } else { color(FG) }).child(cmd.name))
                    .child(div().flex_1().min_w(px(0.0)).truncate().text_xs()
                        .text_color(color(MUTED)).child(cmd.description)),
            );
        }
        div().w_full().min_w(px(0.0)).flex_shrink_0().flex().pl(px(SLASH_LEFT)).child(col)
    }

    fn render_history_overlay(&self) -> impl IntoElement {
        let mut col = div().w_full().min_w(px(0.0)).flex().flex_col().px_4().py_3().gap_2();
        let name = self.model.selected_agent().map(|a| a.name.clone()).unwrap_or_default();
        col = col.child(
            div().text_xs().text_color(color(WORKING))
                .child(format!("Sessions — {}   (Up/Down select, Enter load, Esc close)", name)),
        );
        for (i, session) in self.model.history_sessions.iter().enumerate() {
            let bg = if i == self.model.history_selected { color(SELECTED) } else { color(TOOL_BG) };
            col = col.child(
                div().w_full().min_w(px(0.0)).px_3().py_2().rounded_md().bg(bg)
                    .truncate().text_sm().text_color(color(FG))
                    .child(format!("{}{}  {} msgs  {}",
                        if i == self.model.history_selected { "▸ " } else { "  " },
                        session.name, session.messages, session.preview)),
            );
        }
        div().flex_1().min_h(px(0.0)).overflow_y_scrollbar().child(col)
    }
}

impl Render for super::GuiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("ordust");
        if !self.pending_picks.is_empty() {
            let picks = std::mem::take(&mut self.pending_picks);
            for path in picks {
                self.perform(Action::NewWorkspace { path }, window, cx);
            }
        }
        let height = window.bounds().size.height.as_f32();
        self.geometry = LayoutGeometry {
            sidebar_width: SIDEBAR_WIDTH,
            header_height: HEADER_HEIGHT,
            row_height: ROW_HEIGHT,
            arrow_width: ARROW_WIDTH,
            row_count: self.model.rows.len(),
            input_top: height - STATUS_HEIGHT - INPUT_HEIGHT,
            footer_top: height - STATUS_HEIGHT,
        };
        let mono = cx.theme().mono_font_family.clone();
        let agent = self.model.selected_agent().cloned();
        let label = format!("{}/{}", self.model.provider, self.model.effective_model());
        let header = match &agent {
            Some(a) => format!("{} {}  ·  {}  ·  {}", status_glyph_at(&a.status, self.model.spinner_tick), a.name, shorten(&label, 42), compact_path(&a.cwd, 48)),
            None => format!("ordust  ·  {}", shorten(&label, 42)),
        };
        let header_color = agent.as_ref().map(|a| status_color(&a.status)).unwrap_or_else(|| color(MUTED));
        let cancellable = agent.as_ref().is_some_and(|a| a.status == "working" || a.status == "blocked");
        let prompt_prefix = if self.model.prompt_workspace.is_some() {
            "sys> "
        } else if self.model.prompt_dir.is_some() {
            "dir> "
        } else {
            "❯  "
        };
        let (status_left, status_bar, status_right, status_level) = status_bar_parts(&self.model);
        let status_bar_color = match status_level {
            2 => color(ERROR),
            1 => color(WORKING),
            _ => color(MUTED),
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .bg(color(BG))
            .text_color(color(FG))
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(super::GuiView::on_key_down))
            .id("ordust-root")
            .on_click(cx.listener(super::GuiView::on_click))
            .child(self.render_sidebar(cx))
            .child(div().w(px(1.0)).min_w(px(1.0)).h_full().bg(color(BORDER)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .mx(px(CARD_MARGIN))
                            .mt(px(CARD_MARGIN))
                            .rounded_lg()
                            .overflow_hidden()
                            .border_1()
                            .border_color(color(BORDER))
                            .bg(color(CARD_BG))
                            .flex()
                            .flex_col()
                            .child({
                                let mut header_row = div()
                                    .h(px(CARD_HEADER_HEIGHT))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .px_4()
                                    .border_b_1()
                                    .border_color(color(BORDER))
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(header_color);
                                if cancellable {
                                    header_row = header_row.child(
                                        div().px_2().py_0p5().rounded_md().bg(color(ERROR))
                                            .text_color(color(BG)).mr_2().flex_shrink_0().child("■ Stop"),
                                    );
                                }
                                header_row.child(div().flex_1().min_w(px(0.0)).truncate().child(shorten(&header, 120)))
                            })
                            .child(if self.model.history_open {
                                self.render_history_overlay().into_any_element()
                            } else {
                                self.render_transcript(window, cx).into_any_element()
                            })
                            .child(if self.model.search_open && !self.model.history_open {
                                self.render_search_bar()
                            } else {
                                div().h(px(0.0))
                            })
                            .child(if self.model.slash_popover_visible() {
                                self.render_slash_popover(cx).into_any_element()
                            } else {
                                div().h(px(0.0)).into_any_element()
                            })
                            .child(
                                div()
                                    .h(px(INPUT_HEIGHT))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_4()
                                    .border_t_1()
                                    .border_color(color(BORDER))
                                    .bg(color(CARD_BG))
                                    .child(div().flex_shrink_0().font_family(mono.clone()).text_base()
                                        .text_color(if self.model.in_input() { color(ACCENT) } else { color(MUTED) })
                                        .child(prompt_prefix))
                                    .child(
                                        Input::new(&self.input_state)
                                            .bordered(false)
                                            .appearance(false)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .h(px(30.0)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(STATUS_HEIGHT))
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px_4()
                            .border_t_1()
                            .border_color(color(BORDER))
                            .bg(color(SIDEBAR_BG))
                            .font_family(mono)
                            .text_xs()
                            .text_color(color(MUTED))
                            .child(div().flex_1().min_w(px(0.0)).overflow_hidden().truncate().child(status_left))
                            .child(div().flex_shrink_0().text_color(status_bar_color).child(status_bar))
                            .child(div().min_w(px(0.0)).flex_shrink(1.0).overflow_hidden().truncate().child(status_right)),
                    ),
            )
    }
}
