use super::super::GuiView;
use crate::gui::components::{button, small_button, ButtonKind};
use crate::gui::model::{
    compact_path, needs_attention, tree_detail_line, tree_glyph_at, tree_waiting_text, verify_badge,
    Agent, TreeRow, AGENT_MENU_RIGHT, AGENT_MENU_WIDTH, AGENT_NEST_INDENT, AGENT_PANEL_INDENT,
    AGENT_ROW_HEIGHT, ARROW_WIDTH, FOOTER_INSPECT_WIDTH, HEADER_HEIGHT, MAX_TREE_TEXT,
    NERD_MONO_FONT, ROW_HEIGHT, STATUS_HEIGHT, WAITING_GLYPH, WORKSPACE_REMOVE_WIDTH,
};
use crate::gui::theme::{RADIUS_LG, RADIUS_MD, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Context, Hsla};
use gpui_component::{ActiveTheme, StyledExt as _};

impl GuiView {
    fn workspace_dot_color(&self, ws_id: &str) -> gpui::Hsla {
        let c = self.theme.colors;
        let statuses: Vec<&str> = self.model.state.agents.iter()
            .filter(|a| a.workspace == ws_id).map(|a| a.status.as_str()).collect();
        if statuses.contains(&"error") {
            c.error
        } else if statuses.contains(&"working") || statuses.contains(&"blocked") {
            c.warn
        } else if statuses.contains(&"idle") {
            c.muted
        } else {
            c.done
        }
    }

    fn badge_color(&self, level: &str) -> gpui::Hsla {
        let c = self.theme.colors;
        match level {
            "done" => c.done,
            "error" => c.error,
            "working" => c.accent,
            _ => c.muted,
        }
    }

    fn workspace_attention(&self, ws_id: &str) -> Option<&'static str> {
        let has_error = self.model.state.agents.iter()
            .any(|a| a.workspace == ws_id && a.status == "error");
        if has_error { Some("error") } else { None }
    }

    fn glyph_color(&self, glyph: &str, status: &str) -> Hsla {
        if glyph == WAITING_GLYPH {
            self.theme.colors.working
        } else {
            self.theme.status_color(status)
        }
    }

    fn agent_badges(&self, agent: &Agent, queued: usize) -> Vec<(String, Hsla)> {
        let c = self.theme.colors;
        let mut badges = Vec::new();
        if queued > 0 {
            badges.push((format!("{} queued", queued), c.accent));
        }
        if let Some(level) = needs_attention(&agent.status) {
            badges.push((level.to_string(), if level == "error" { c.error } else { c.warn }));
        }
        if agent.pending_approval.is_some() {
            badges.push(("approval".into(), c.warn));
        }
        badges
    }

    fn agent_kebab(&self, _cx: &mut Context<Self>) -> gpui::Div {
        let c = self.theme.colors;
        div()
            .w(px(AGENT_MENU_WIDTH))
            .h(px(AGENT_ROW_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_SM))
            .hover(move |s| s.bg(c.hover))
            .text_sm()
            .text_color(c.muted)
            .child("⋯")
    }

    fn render_badge_row(&self, agent: &Agent, queued: usize) -> gpui::Div {
        let c = self.theme.colors;
        let mut row = div().flex_shrink_0().flex().items_center().gap_1();
        for (text, color) in self.agent_badges(agent, queued) {
            row = row.child(div().px(px(SPACE_XS)).rounded(px(RADIUS_SM))
                .bg(c.tool_bg).text_color(color).text_xs().child(text));
        }
        row
    }

    fn render_parent_row(&self, idx: usize, row: &TreeRow, cx: &mut Context<Self>) -> gpui::Div {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let TreeRow::Agent { agent, .. } = row else { unreachable!() };
        let selected = idx == self.model.selected;
        let queued = self.model.queued.get(&agent.id).copied().unwrap_or(0);
        let glyph = tree_glyph_at(row, self.model.spinner_tick);
        let color = self.glyph_color(glyph, &agent.status);
        let mut el = div()
            .h(px(AGENT_ROW_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .mx(px(AGENT_MENU_RIGHT))
            .pl(px(SPACE_SM))
            .rounded(px(RADIUS_LG))
            .bg(if selected { c.selected } else { c.tool_bg })
            .border_1()
            .border_color(if selected { c.accent } else { c.border })
            .overflow_hidden()
            .child(div().w(px(16.0)).flex_shrink_0().font_family(NERD_MONO_FONT)
                .text_base().text_color(color).child(glyph))
            .child(div().flex_1().min_w(px(0.0)).truncate().font_family(mono)
                .text_xs().font_semibold().text_color(c.fg)
                .child(agent.name.chars().take(MAX_TREE_TEXT).collect::<String>()));
        if let Some(wait) = tree_waiting_text(row) {
            el = el.child(div().flex_shrink_0().text_xs().text_color(c.muted).child(wait.to_string()));
        }
        el.child(self.render_badge_row(agent, queued))
            .child(self.agent_kebab(cx))
    }

    fn render_child_row(&self, idx: usize, row: &TreeRow, depth: usize, cx: &mut Context<Self>) -> gpui::Div {
        let c = self.theme.colors;
        let mono = cx.theme().mono_font_family.clone();
        let TreeRow::Agent { agent, .. } = row else { unreachable!() };
        let selected = idx == self.model.selected;
        let queued = self.model.queued.get(&agent.id).copied().unwrap_or(0);
        let glyph = tree_glyph_at(row, self.model.spinner_tick);
        let color = self.glyph_color(glyph, &agent.status);
        let nest = ((depth - 1) as f32 * AGENT_NEST_INDENT).min(42.0);
        let mut el = div()
            .h(px(AGENT_ROW_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(SPACE_SM))
            .ml(px(nest))
            .pl(px(SPACE_SM))
            .rounded(px(RADIUS_MD))
            .bg(if selected { c.selected } else { c.hover.opacity(0.35) })
            .border_l_2()
            .border_color(if depth > 1 { c.border } else { c.border.opacity(0.0) })
            .child(div().flex_1().min_w(px(0.0)).flex().flex_col().justify_center()
                .child(div().flex().items_center().gap_1().min_w(px(0.0))
                    .child(div().w(px(14.0)).flex_shrink_0().font_family(NERD_MONO_FONT)
                        .text_sm().text_color(color).child(glyph))
                    .child(div().flex_1().min_w(px(0.0)).truncate().font_family(mono.clone())
                        .text_xs().text_color(c.fg)
                        .child(agent.name.chars().take(MAX_TREE_TEXT).collect::<String>()))
                    .child(self.render_badge_row(agent, queued)))
                .child(div().font_family(mono).text_xs().text_color(c.muted)
                    .overflow_hidden().text_ellipsis().whitespace_nowrap().pl(px(20.0))
                    .child(tree_detail_line(row).unwrap_or_default())))
            .child(self.agent_kebab(cx));
        if selected {
            el = el.border_l_2().border_color(c.accent);
        }
        el
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let width = self.model.sidebar_width;
        let mut list = div()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .id("sidebar-rows")
            .track_scroll(&self.sidebar_scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let rows = &self.model.rows;
        let mut idx = 0;
        while idx < rows.len() {
            match &rows[idx] {
                TreeRow::Agent { depth: 0, .. } => {
                    list = list.child(self.render_parent_row(idx, &rows[idx], cx));
                    idx += 1;
                }
                TreeRow::Agent { .. } => {
                    let mut panel = div()
                        .ml(px(AGENT_PANEL_INDENT))
                        .mr(px(AGENT_MENU_RIGHT))
                        .border_l_2()
                        .border_color(c.accent.opacity(0.45))
                        .bg(c.code_bg)
                        .rounded_tr(px(RADIUS_LG))
                        .rounded_br(px(RADIUS_LG));
                    while idx < rows.len() {
                        if let TreeRow::Agent { depth, .. } = &rows[idx] {
                            if *depth >= 1 {
                                panel = panel.child(self.render_child_row(idx, &rows[idx], *depth, cx));
                                idx += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    list = list.child(panel);
                }
                TreeRow::Workspace { workspace, collapsed, agent_count } => {
                    let bg = if idx == self.model.selected { c.selected } else { c.sidebar_bg };
                    let badge = self.workspace_attention(&workspace.id);
                    let mut el = div()
                        .h(px(ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(SPACE_SM))
                        .mx(px(SPACE_XS))
                        .rounded(px(RADIUS_MD))
                        .bg(bg)
                        .border_l_2()
                        .border_color(if idx == self.model.selected { c.accent } else { c.border.opacity(0.0) })
                        .child(div().w(px(ARROW_WIDTH - 8.0)).text_color(c.muted)
                            .child(if *collapsed { "▸" } else { "▾" }))
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full()
                            .bg(self.workspace_dot_color(&workspace.id)))
                        .child(div().flex_1().min_w(px(0.0)).overflow_hidden().text_ellipsis()
                            .text_sm().text_color(c.fg)
                            .child(format!("{}  {}", workspace.name, compact_path(&workspace.path, 22))))
                        .child(div().text_xs().text_color(c.muted).child(format!("{}", agent_count)));
                    if let Some(verify) = workspace.verify.as_ref() {
                        let (verify_text, verify_level) = verify_badge(Some(verify));
                        el = el.child(div().px(px(SPACE_XS)).rounded(px(RADIUS_SM)).bg(c.tool_bg)
                            .text_color(self.badge_color(verify_level))
                            .text_xs().child(verify_text));
                    }
                    if let Some(text) = badge {
                        el = el.child(div().px(px(SPACE_XS)).rounded(px(RADIUS_SM))
                            .bg(c.error).text_color(c.on_color).text_xs().child(text));
                    }
                    let armed = self.model.armed_workspace_remove.as_deref() == Some(workspace.id.as_str());
                    list = list.child(el.child(small_button(format!("remove-ws-{}", workspace.id), "−", armed, &c)
                        .w(px(WORKSPACE_REMOVE_WIDTH))
                        .h(px(20.0))));
                    idx += 1;
                }
                TreeRow::Gap => {
                    list = list.child(div().h(px(ROW_HEIGHT)).flex_shrink_0());
                    idx += 1;
                }
            }
        }
        let theme_icon = match self.theme.mode {
            crate::gui::theme::ThemeMode::Dark => "☀",
            crate::gui::theme::ThemeMode::Light => "☾",
        };
        let footer = div()
            .h(px(STATUS_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .px(px(SPACE_SM))
            .border_t_1()
            .border_color(c.border)
            .text_xs()
            .text_color(c.muted)
            .child(button("theme-toggle", theme_icon, ButtonKind::Ghost, &c)
                .w(px(24.0)).h(px(20.0)).px(px(0.0)))
            .child(button("font-smaller", "A-", ButtonKind::Ghost, &c)
                .w(px(24.0)).h(px(20.0)).px(px(0.0)))
            .child(button("font-larger", "A+", ButtonKind::Ghost, &c)
                .w(px(24.0)).h(px(20.0)).px(px(0.0)))
            .child(button("inspect-toggle", "inspect",
                if self.model.inspect_mode { ButtonKind::Primary } else { ButtonKind::Ghost }, &c)
                .w(px(FOOTER_INSPECT_WIDTH)).h(px(20.0)).px(px(0.0)))
            .child(div().flex_1().min_w(px(0.0)).overflow_hidden().text_ellipsis()
                .child(format!("{} · {}px", self.theme.mode.as_str(), self.theme.font_size)));
        div()
            .w(px(width))
            .min_w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .bg(c.sidebar_bg)
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(SPACE_MD))
                    .text_xs()
                    .font_semibold()
                    .text_color(c.muted)
                    .child("Workspaces")
                    .child(button("new-workspace", "+", ButtonKind::Secondary, &c)
                        .w(px(22.0)).h(px(22.0)).px(px(0.0))),
            )
            .child(list)
            .child(footer)
    }
}
