use ordust::gui::model::{
    command_palette::PALETTE_COMMANDS, keymap::{bindings_for, help_text, KEYMAP, SECTIONS},
    Action, Focus, GuiState, KeyInput, HELP,
};
use ordust::gui::theme::{DARK_PALETTE, LIGHT_PALETTE};
use ordust::State;
use std::path::PathBuf;

fn view() -> GuiState {
    let dir = PathBuf::from("/tmp/ordust-b7-palette");
    let _ = std::fs::create_dir_all(&dir);
    GuiState::with_model(State::default(), &dir, "test-model", 1000)
}

fn key(name: &str, control: bool) -> KeyInput {
    KeyInput { key: name.into(), control, alt: false, shift: false }
}

fn contrast(fg: u32, bg: u32) -> f32 {
    fn lin(c: u32) -> f32 {
        let v = c as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }
    fn lum(hex: u32) -> f32 {
        let r = lin((hex >> 16) & 0xff);
        let g = lin((hex >> 8) & 0xff);
        let b = lin(hex & 0xff);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    let a = lum(fg);
    let b = lum(bg);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn palette_catalog_covers_existing_actions_and_filters() {
    assert!(PALETTE_COMMANDS.len() >= 25);
    for id in [
        "focus-input", "focus-sidebar", "next-agent", "prev-agent",
        "new-workspace-picker", "rename-workspace", "remove-workspace", "worktree-workspace",
        "new-session", "open-history", "rename-agent", "export-markdown",
        "compact-history", "remove-agent", "cancel-turn", "model-picker",
        "search-transcript", "copy-selection", "toggle-theme", "font-larger", "font-smaller",
        "help", "quit",
    ] {
        assert!(PALETTE_COMMANDS.iter().any(|c| c.id == id), "missing {}", id);
    }
    let mut v = view();
    assert!(v.open_palette());
    assert_eq!(v.palette_items().len(), PALETTE_COMMANDS.len());
    v.palette_push("theme");
    let items = v.palette_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "toggle-theme");
    v.palette_push("zzzz");
    assert!(v.palette_items().is_empty());
    for _ in 0..9 {
        v.palette_backspace();
    }
    assert_eq!(v.palette_items().len(), PALETTE_COMMANDS.len());
}

#[test]
fn palette_selection_wrap_execute_and_close() {
    let mut v = view();
    assert!(v.open_palette());
    v.palette_push("quit");
    assert_eq!(v.palette_selected, 0);
    v.palette_move(1);
    assert_eq!(v.palette_selected, 0);
    assert_eq!(v.palette_execute_selected(), Action::Quit);
    assert!(!v.palette_open);

    v.open_palette();
    v.palette_push("verify");
    assert!(v.palette_items().is_empty());
    assert_eq!(v.palette_execute(0), Action::Redraw);
    assert!(v.palette_open);
    assert_eq!(v.handle_key(key("escape", false)), Action::Redraw);
    assert!(!v.palette_open);

    v.open_palette();
    v.palette_push("theme");
    assert_eq!(v.handle_key(key("enter", false)), Action::SetTheme { raw: "toggle".into() });
    assert!(!v.palette_open);

    v.open_palette();
    assert_eq!(v.handle_key(key("escape", false)), Action::Redraw);
    assert!(!v.palette_open);
}

#[test]
fn palette_blocks_global_and_slash_keys_while_open() {
    let mut v = view();
    v.open_palette();
    assert_eq!(v.handle_key(key("c", true)), Action::None);
    assert_eq!(v.handle_key(key("d", true)), Action::None);
    assert_eq!(v.handle_key(key("f", true)), Action::None);
    assert_eq!(v.handle_key(key("q", false)), Action::Redraw);
    assert_eq!(v.handle_key(key("t", false)), Action::Redraw);
    assert_eq!(v.handle_key(key("?", false)), Action::Redraw);
    assert!(!v.search_open);
    assert!(!v.help_open);
    assert_eq!(v.palette_query, "qt?");
    assert_eq!(v.handle_key(key("backspace", false)), Action::Redraw);
    assert_eq!(v.palette_query, "qt");
    assert_eq!(v.handle_key(key("k", true)), Action::Redraw);
    assert!(!v.palette_open);
    assert_eq!(v.handle_key(key("k", true)), Action::Redraw);
    assert!(v.palette_open);
}

#[test]
fn help_overlay_from_single_keymap_source() {
    assert!(KEYMAP.len() >= 30);
    assert!(!SECTIONS.is_empty());
    assert_eq!(HELP, help_text());
    for section in SECTIONS {
        assert!(!bindings_for(section).is_empty(), "empty section {}", section);
    }
    for binding in KEYMAP {
        assert!(!binding.keys.is_empty());
        assert!(!binding.description.is_empty());
        assert!(HELP.contains(binding.keys));
    }
    let mut v = view();
    v.focus = Focus::Sidebar;
    assert_eq!(v.handle_key(key("?", false)), Action::Redraw);
    assert!(v.help_open);
    assert_eq!(v.handle_key(key("down", false)), Action::Redraw);
    assert_eq!(v.help_scroll, 1);
    v.scroll_help(-100);
    assert_eq!(v.help_scroll, 0);
    assert_eq!(v.handle_key(key("escape", false)), Action::Redraw);
    assert!(!v.help_open);
    v.focus = Focus::Input;
    assert_eq!(v.handle_key(key("f1", false)), Action::Redraw);
    assert!(v.help_open);
    assert_eq!(v.handle_key(key("escape", false)), Action::Redraw);
    assert!(!v.help_open);
}

#[test]
fn dark_and_light_text_tokens_meet_wcag_aa_contrast() {
    for p in [DARK_PALETTE, LIGHT_PALETTE] {
        for fg in [p.fg, p.muted, p.warn, p.error, p.accent, p.done, p.working] {
            for bg in [p.card_bg, p.sidebar_bg, p.tool_bg, p.user_bg, p.selected] {
                assert!(contrast(fg, bg) >= 4.5,
                    "low contrast {:#x} on {:#x}: {:.2}", fg, bg, contrast(fg, bg));
            }
        }
        assert!(contrast(p.button_fg, p.primary_bg) >= 4.5);
        assert!(contrast(p.button_fg, p.danger_bg) >= 4.5);
        assert!(contrast(p.on_color, p.error) >= 4.5);
    }
}
