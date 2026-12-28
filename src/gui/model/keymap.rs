#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub keys: &'static str,
    pub hits: &'static [&'static str],
    pub description: &'static str,
    pub section: &'static str,
    pub scope: &'static str,
}

pub const SECTIONS: &[&str] = &[
    "Navigation",
    "Input",
    "Search & Sessions",
    "Workspace",
    "Agent",
    "Approval & Help",
    "Appearance & Slash",
];

macro_rules! keymap_help {
    (($keys:literal, $description:literal)) => { concat!($keys, " ", $description) };
    (($keys:literal, $description:literal), $(($rk:literal, $rd:literal)),+ $(,)?) => {
        concat!($keys, " ", $description, " | ", keymap_help!($(($rk, $rd)),+))
    };
}

macro_rules! keymap {
    ($(($keys:literal, [$($hit:literal),*], $description:literal, $section:literal, $scope:literal)),+ $(,)?) => {
        pub const KEYMAP: &[KeyBinding] = &[
            $(KeyBinding { keys: $keys, hits: &[$($hit),*], description: $description, section: $section, scope: $scope }),+
        ];
        pub const HELP: &str = keymap_help!($(($keys, $description)),+);
    };
}

keymap!(
    ("Tab", ["tab"], "toggle sidebar/input focus", "Navigation", "global"),
    ("↑/↓ j/k", ["up", "down", "j", "k"], "move sidebar selection", "Navigation", "sidebar"),
    ("←/→", ["left", "right"], "collapse/expand workspace", "Navigation", "sidebar"),
    ("PgUp/PgDn", ["pageup", "pagedown"], "scroll transcript", "Navigation", "global"),
    ("wheel", [], "scroll transcript", "Navigation", "global"),
    ("drag / Ctrl+C", [], "select lines / copy", "Navigation", "global"),
    ("Ctrl+K", [], "open command palette", "Navigation", "global"),
    ("?", ["?"], "open keybinding help", "Navigation", "sidebar"),
    ("F1", ["f1"], "open keybinding help", "Navigation", "global"),
    ("q", ["q"], "quit", "Navigation", "sidebar"),
    ("Ctrl+D", [], "quit", "Navigation", "global"),
    ("Enter", ["enter"], "submit prompt or confirm", "Input", "global"),
    ("Shift+Enter", [], "insert newline", "Input", "input"),
    ("↑/↓", ["up", "down"], "prompt history", "Input", "input"),
    ("Ctrl+↑/↓", [], "prompt history in multi-line drafts", "Input", "input"),
    ("@", [], "file/agent mention popover", "Input", "input"),
    ("/…", [], "slash command popover", "Input", "input"),
    ("Esc", ["escape"], "close overlay or cancel input/turn", "Input", "global"),
    ("Ctrl+F", [], "search transcript", "Search & Sessions", "global"),
    ("/", ["/"], "search transcript (sidebar focus)", "Search & Sessions", "sidebar"),
    ("Enter/n", ["enter", "n"], "next search match", "Search & Sessions", "modal"),
    ("Shift+Enter/p", [], "previous search match", "Search & Sessions", "modal"),
    ("h", ["h"], "session history overlay", "Search & Sessions", "sidebar"),
    ("↑/↓ j/k", [], "select session in overlay", "Search & Sessions", "modal"),
    ("Enter", [], "load selected session", "Search & Sessions", "modal"),
    ("d / r / e", [], "delete / rename / export session", "Search & Sessions", "modal"),
    ("Ctrl+N", ["n"], "new session (sidebar)", "Search & Sessions", "global"),
    ("drop folder", [], "add workspace by dropping folder", "Workspace", "global"),
    ("+", ["+"], "pick folder for new workspace", "Workspace", "sidebar"),
    ("w", ["w"], "new workspace by path", "Workspace", "sidebar"),
    ("m", ["m"], "rename workspace", "Workspace", "sidebar"),
    ("−", [], "double-click remove workspace", "Workspace", "sidebar"),
    ("X", ["X"], "confirm remove workspace", "Workspace", "sidebar"),
    ("g", ["g"], "git worktree workspace", "Workspace", "sidebar"),
    ("o", ["o"], "open workspace in editor", "Workspace", "sidebar"),
    ("s", ["s"], "workspace system prompt", "Workspace", "sidebar"),
    ("A", ["A"], "acceptance command", "Workspace", "sidebar"),
    ("v", ["v"], "verify workspace (cached)", "Workspace", "sidebar"),
    ("l", ["l"], "land workspace (verify + commit)", "Workspace", "sidebar"),
    ("c", ["c"], "compact idle/done agent history", "Agent", "sidebar"),
    ("x", ["x"], "remove agent and descendants", "Agent", "sidebar"),
    ("n", ["n"], "spawn child agent", "Agent", "sidebar"),
    ("S", ["S"], "stop agent subtree", "Agent", "sidebar"),
    ("r", ["r"], "rename agent", "Agent", "sidebar"),
    ("e", ["e"], "export transcript to markdown", "Agent", "sidebar"),
    ("y/n", [], "approve or deny pending tool call", "Approval & Help", "global"),
    ("t", ["t"], "toggle dark/light theme", "Appearance & Slash", "sidebar"),
    ("Ctrl+=/-/0", [], "increase/decrease/reset font", "Appearance & Slash", "global"),
    ("/theme /font", [], "theme and font slash commands", "Appearance & Slash", "input"),
    ("/new /clear /compact /model /export /verify /land /help", [], "slash commands", "Appearance & Slash", "input"),
);

pub fn help_text() -> String {
    KEYMAP.iter()
        .map(|b| format!("{} {}", b.keys, b.description))
        .collect::<Vec<_>>()
        .join(" | ")
}

pub fn bindings_for(section: &str) -> Vec<&'static KeyBinding> {
    KEYMAP.iter().filter(|b| b.section == section).collect()
}

pub fn question_key_captures(in_input: bool) -> bool {
    !in_input
}

pub fn sidebar_keys() -> Vec<&'static str> {
    KEYMAP.iter()
        .filter(|b| b.scope == "sidebar")
        .flat_map(|b| b.hits.iter().copied())
        .collect()
}
