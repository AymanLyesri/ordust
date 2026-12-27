use super::theme::{Colors, RADIUS_LG, RADIUS_MD, RADIUS_SM, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS};
use gpui::{div, prelude::*, px, Div, ElementId, Hsla, SharedString, Stateful};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, c: &Colors) -> Stateful<Div> {
    let label: SharedString = label.into();
    let (bg, hover, fg) = match kind {
        ButtonKind::Primary => (Some(c.primary_bg), c.primary_hover, c.on_color),
        ButtonKind::Secondary => (Some(c.tool_bg), c.selected, c.button_fg),
        ButtonKind::Danger => (Some(c.danger_bg), c.danger_hover, c.on_color),
        ButtonKind::Ghost => (None, c.selected, c.muted),
    };
    let mut el = div()
        .id(id)
        .h(px(22.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .px(px(SPACE_SM))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(if kind == ButtonKind::Ghost { c.border.opacity(0.0) } else { c.border })
        .text_xs()
        .text_color(fg)
        .child(label);
    if let Some(bg) = bg {
        el = el.bg(bg);
    }
    el.hover(move |s| s.bg(hover))
}

pub fn small_button(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, c: &Colors) -> Stateful<Div> {
    let label: SharedString = label.into();
    let mut el = div()
        .id(id)
        .w(px(24.0))
        .h(px(20.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_SM))
        .text_xs()
        .text_color(if active { c.on_color } else { c.muted })
        .child(label);
    if active {
        el = el.bg(c.error);
    } else {
        el = el.bg(c.tool_bg);
    }
    el.hover(move |s| s.bg(if active { c.danger_hover } else { c.selected }))
}

pub fn badge(label: impl Into<SharedString>, fg: Hsla, bg: Hsla) -> Div {
    let label: SharedString = label.into();
    div()
        .px(px(SPACE_XS))
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .child(label)
}

pub fn pill(label: impl Into<SharedString>, tone: &str, c: &Colors) -> Div {
    let (fg, bg) = match tone {
        "done" => (c.done, c.tool_bg),
        "error" => (c.on_color, c.error),
        "working" | "warn" => (c.warn, c.tool_bg),
        "accent" => (c.accent, c.tool_bg),
        _ => (c.muted, c.tool_bg),
    };
    badge(label, fg, bg)
}

pub fn card(c: &Colors) -> Div {
    div()
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(c.border)
        .bg(c.card_bg)
        .overflow_hidden()
}

pub fn panel(c: &Colors) -> Div {
    div()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(c.border)
        .bg(c.tool_bg)
        .overflow_hidden()
}

pub fn popover(width: f32, c: &Colors) -> Div {
    div()
        .w(px(width))
        .min_w(px(0.0))
        .max_h(px(320.0))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(c.border)
        .bg(c.card_bg)
        .shadow_md()
        .overflow_hidden()
        .flex()
        .flex_col()
        .py(px(SPACE_XS))
}

pub fn modal_backdrop(c: &Colors) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(c.overlay)
}

pub fn modal_card(width: f32, c: &Colors) -> Div {
    div()
        .w(px(width))
        .min_w(px(0.0))
        .max_h(px(520.0))
        .flex()
        .flex_col()
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(c.border)
        .bg(c.card_bg)
        .shadow_lg()
        .overflow_hidden()
}

pub fn modal_header(title: impl Into<SharedString>, hint: impl Into<SharedString>, c: &Colors) -> Div {
    let title: SharedString = title.into();
    let hint: SharedString = hint.into();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px(px(SPACE_LG))
        .py(px(SPACE_MD))
        .border_b_1()
        .border_color(c.border)
        .child(div().text_sm().text_color(c.fg).child(title))
        .child(div().text_xs().text_color(c.muted).child(hint))
}

pub fn list_row(id: impl Into<ElementId>, selected: bool, c: &Colors) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .min_w(px(0.0))
        .px(px(SPACE_MD))
        .py(px(SPACE_SM))
        .rounded(px(RADIUS_SM))
        .bg(if selected { c.selected } else { c.card_bg })
        .text_sm()
        .text_color(if selected { c.accent } else { c.fg })
        .hover(move |s| s.bg(if selected { c.selected } else { c.hover }))
}

pub fn empty_state(text: impl Into<SharedString>, c: &Colors) -> Div {
    let text: SharedString = text.into();
    div()
        .px(px(SPACE_LG))
        .py(px(SPACE_LG))
        .text_sm()
        .text_color(c.muted)
        .child(text)
}

pub fn key_hint(key: impl Into<SharedString>, label: impl Into<SharedString>, c: &Colors) -> Div {
    let key: SharedString = key.into();
    let label: SharedString = label.into();
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .child(badge(key, c.fg, c.tool_bg).border_1().border_color(c.border))
        .child(div().text_color(c.muted).child(label))
}

pub fn section_label(text: impl Into<SharedString>, c: &Colors) -> Div {
    let text: SharedString = text.into();
    div()
        .px(px(SPACE_MD))
        .py(px(SPACE_XS))
        .text_xs()
        .text_color(c.muted)
        .child(text)
}

pub fn token_swatch(c: &Colors) -> Div {
    div().w(px(SPACE_SM)).h(px(SPACE_SM)).rounded_full().bg(c.accent)
}
