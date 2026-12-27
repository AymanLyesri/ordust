use super::{
    color, status_color, ACCENT, ARROW_WIDTH, BG, BORDER, CARD_BG, CARD_HEADER_HEIGHT, CARD_MARGIN,
    DONE, ERROR, FG, HEADER_HEIGHT, INPUT_HEIGHT, MUTED, ROW_HEIGHT, SELECTED, SIDEBAR_BG,
    SIDEBAR_WIDTH, STATUS_HEIGHT, TOOL_BG, USER_BG, WORKING,
};
use crate::gui::model::{
    compact_path, format_tree_row, shorten, status_bar_parts, status_glyph, tree_detail_line,
    AGENT_ROW_HEIGHT, LayoutGeometry, TranscriptKind, TreeRow,
};
use gpui::{div, prelude::*, px, Context, Render, Window};
use gpui_component::{input::Input, scroll::Scrollbar, ActiveTheme, StyledExt as _};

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
                    if let Some(text) = badge {
                        el = el.child(div().px_1().rounded_sm()
                            .bg(color(ERROR))
                            .text_color(color(BG)).text_xs().child(text));
                    }
                    el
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
                            .child(format_tree_row(row, queued)))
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

    fn render_transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let lines = self.model.transcript_lines();
        let mut body = div().flex().flex_col().px_4().py_3().gap_2();
        if let Some(question) = self.model.selected_agent().and_then(|a| a.pending_question.clone()) {
            body = body.child(
                div().px_3().py_1().rounded_md().bg(color(TOOL_BG))
                    .text_sm().whitespace_normal().font_family(mono.clone())
                    .text_color(color(WORKING))
                    .child(format!("needs you  {}", shorten(&question.replace(['\r', '\n'], " "), 400))),
            );
        }
        if let Some(approval) = self.model.selected_agent().and_then(|a| a.pending_approval.clone()) {
            body = body.child(
                div().px_3().py_1().rounded_md().bg(color(TOOL_BG))
                    .text_sm().whitespace_normal().font_family(mono.clone())
                    .text_color(color(WORKING))
                    .child(format!("Approve {} {}? y/n", approval.tool,
                        shorten(&approval.summary.replace(['\r', '\n'], " "), 300))),
            );
        }
        if lines.is_empty() {
            body = body.child(
                div().text_color(color(MUTED)).text_sm().font_family(mono.clone())
                    .child("No messages yet. Press w or + to add a workspace, then Enter to send a prompt."),
            );
        }
        for line in lines {
            let (prefix, text_color, block_bg) = match line.kind {
                TranscriptKind::User => ("you  ", color(FG), Some(color(USER_BG))),
                TranscriptKind::Assistant => ("", color(FG), None),
                TranscriptKind::ToolCall => ("tool ", color(ACCENT), Some(color(TOOL_BG))),
                TranscriptKind::ToolResult => ("result ", color(MUTED), Some(color(TOOL_BG))),
                TranscriptKind::Notice => ("notice ", color(MUTED), Some(color(TOOL_BG))),
                TranscriptKind::Error => ("error ", color(ERROR), Some(color(TOOL_BG))),
            };
            let mut item = div().text_sm().whitespace_normal().font_family(mono.clone())
                .text_color(text_color).child(format!("{}{}", prefix, line.text));
            if let Some(bg) = block_bg {
                item = item.px_3().py_1().rounded_md().bg(bg);
            }
            body = body.child(item);
        }
        div()
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .size_full()
                    .id("transcript-scroll")
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .on_scroll(cx.listener(super::GuiView::on_scroll))
                    .child(body),
            )
            .child(Scrollbar::vertical(&self.transcript_scroll))
    }
}

impl Render for super::GuiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("ordust");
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
        let header = match &agent {
            Some(a) => format!("{} {}  ·  {}  ·  {}", status_glyph(&a.status), a.name, self.model.model, compact_path(&a.cwd, 48)),
            None => format!("ordust  ·  {}", self.model.model),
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
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .mx(px(CARD_MARGIN))
                            .mt(px(CARD_MARGIN))
                            .rounded_lg()
                            .border_1()
                            .border_color(color(BORDER))
                            .bg(color(CARD_BG))
                            .flex()
                            .flex_col()
                            .child({
                                let mut header_row = div()
                                    .h(px(CARD_HEADER_HEIGHT))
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
                                            .text_color(color(BG)).mr_2().child("■ Stop"),
                                    );
                                }
                                header_row.child(header)
                            })
                            .child(self.render_transcript(cx))
                            .child(
                                div()
                                    .h(px(INPUT_HEIGHT))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_4()
                                    .border_t_1()
                                    .border_color(color(BORDER))
                                    .bg(color(CARD_BG))
                                    .child(div().font_family(mono.clone()).text_base()
                                        .text_color(if self.model.in_input() { color(ACCENT) } else { color(MUTED) })
                                        .child(prompt_prefix))
                                    .child(
                                        Input::new(&self.input_state)
                                            .bordered(false)
                                            .appearance(false)
                                            .flex_1()
                                            .h(px(30.0)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(STATUS_HEIGHT))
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
                            .child(status_left)
                            .child(div().text_color(status_bar_color).child(status_bar))
                            .child(status_right),
                    ),
            )
    }
}
