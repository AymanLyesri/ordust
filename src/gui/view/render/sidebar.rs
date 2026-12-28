use super::super::GuiView;
use crate::gui::components::{button, small_button, ButtonKind};
use crate::gui::model::{
    compact_path, format_tree_row_at, tree_detail_line, verify_badge, TreeRow, AGENT_ROW_HEIGHT,
    ARROW_WIDTH, FOOTER_INSPECT_WIDTH, HEADER_HEIGHT, ROW_HEIGHT, STATUS_HEIGHT, WORKSPACE_REMOVE_WIDTH,
};
use crate::gui::theme::{RADIUS_MD, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Context};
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
        for (i, row) in self.model.rows.iter().enumerate() {
            let bg = if i == self.model.selected { c.selected } else { c.sidebar_bg };
            let row_el = match row {
                TreeRow::Workspace { workspace, collapsed, agent_count } => {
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
                        .border_color(if i == self.model.selected { c.accent } else { c.border.opacity(0.0) })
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
                    el.child(small_button(format!("remove-ws-{}", workspace.id), "−", armed, &c)
                        .w(px(WORKSPACE_REMOVE_WIDTH))
                        .h(px(20.0)))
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
                        .px(px(SPACE_SM))
                        .mx(px(SPACE_XS))
                        .rounded(px(RADIUS_MD))
                        .bg(bg)
                        .border_l_2()
                        .border_color(if i == self.model.selected { c.accent } else { c.border.opacity(0.0) })
                        .child(div().font_family(mono.clone())
                            .text_xs().text_color(self.theme.status_color(&agent.status))
                            .overflow_hidden().text_ellipsis().whitespace_nowrap()
                            .child(format_tree_row_at(row, queued, self.model.spinner_tick)))
                        .child(div().font_family(mono)
                            .text_xs().text_color(c.muted)
                            .overflow_hidden().text_ellipsis().whitespace_nowrap()
                            .child(tree_detail_line(row).unwrap_or_default()))
                }
                TreeRow::Gap => div().h(px(ROW_HEIGHT)).flex_shrink_0(),
            };
            list = list.child(row_el);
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
