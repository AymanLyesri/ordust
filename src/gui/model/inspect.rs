use super::{
    context_percent, empty_state_rows, format_tree_row_at, hit_test, hit_test_slash, matching_lines, prefs, shorten,
    status_bar_parts,
    tree_row_top, GuiState, LayoutGeometry, TreeRow, AGENT_MENU_RIGHT, AGENT_MENU_WIDTH,
    AGENT_ROW_HEIGHT, CARD_MARGIN, CONTEXT_MENU_HINT_HEIGHT, CONTEXT_MENU_PAD,
    CONTEXT_MENU_ROW_HEIGHT, HEADER_HEIGHT, HELP_ROW_HEIGHT, HELP_WIDTH, MENTION_ROW_HEIGHT,
    PALETTE_ROW_HEIGHT, PALETTE_WIDTH, SLASH_LEFT, SLASH_PAD, SLASH_ROW_HEIGHT, SLASH_WIDTH,
    STATUS_HEIGHT,
};
use serde_json::{json, Value};

pub const INSPECT_HINT: &str = "inspect: click an element to copy its info";

pub struct InspectRequest<'a> {
    pub view: &'a GuiState,
    pub geometry: &'a LayoutGeometry,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub transcript_top: f32,
    pub transcript_scroll: f32,
}

pub struct InspectInfo {
    pub value: Value,
    pub json: String,
    pub id: String,
    pub status: String,
}

fn build(
    screen: &str,
    source_hint: &str,
    id: &str,
    kind: &str,
    label: &str,
    text: &str,
    bounds: (f32, f32, f32, f32),
    action: &str,
    state: Value,
) -> InspectInfo {
    let value = json!({
        "screen": screen,
        "component": kind,
        "source_hint": source_hint,
        "id": id,
        "kind": kind,
        "label": label,
        "text": text,
        "bounds": {
            "x": bounds.0.round() as i32,
            "y": bounds.1.round() as i32,
            "w": bounds.2.round() as i32,
            "h": bounds.3.round() as i32
        },
        "action": action,
        "state": state,
    });
    let json = serde_json::to_string_pretty(&value).unwrap_or_default();
    InspectInfo { value, json, id: id.to_string(), status: format!("inspect copied: {}", id) }
}

pub fn inspect_screen(view: &GuiState) -> &'static str {
    if view.context_menu.is_open() { "context-menu" }
    else if view.palette_open { "command-palette" }
    else if view.help_open { "help" }
    else if view.history_open { "history" }
    else if view.model_picker_open { "model-picker" }
    else if view.search_open { "search" }
    else if view.slash_popover_visible() { "slash" }
    else if view.mention_popover_visible() { "mention" }
    else { "main" }
}

fn content_left(g: &LayoutGeometry) -> f32 {
    g.sidebar_width + 5.0 + CARD_MARGIN + 1.0
}

fn overlay_info(req: &InspectRequest, screen: &str) -> Option<InspectInfo> {
    let view = req.view;
    let g = req.geometry;
    let x = req.x;
    let y = req.y;
    match screen {
        "context-menu" => {
            let menu = &view.context_menu;
            let (left, top) = menu.rect(req.width, req.height);
            let w = menu.width(req.width);
            let h = menu.height();
            let bounds = (left, top, w, h);
            if let Some(i) = menu.hit_test(x, y, req.width, req.height) {
                let item = &menu.items[i];
                return Some(build(screen, "src/gui/view/render/context_menu.rs",
                    &format!("context-menu-item-{}", i), "context-menu-item", &item.label,
                    &item.label, (left, top + CONTEXT_MENU_PAD + i as f32 * CONTEXT_MENU_ROW_HEIGHT,
                        w, CONTEXT_MENU_ROW_HEIGHT), "none",
                    json!({ "selected": i == menu.selected, "enabled": item.enabled, "destructive": item.destructive })));
            }
            Some(build(screen, "src/gui/view/render/context_menu.rs", "context-menu", "menu",
                "Context menu", &menu.hint, bounds, "none",
                json!({ "selected": menu.selected, "items": menu.items.len(), "hint_height": CONTEXT_MENU_HINT_HEIGHT })))
        }
        "command-palette" => {
            let items = view.palette_items();
            let card_w = PALETTE_WIDTH;
            let card_h = (100.0 + items.len() as f32 * PALETTE_ROW_HEIGHT + 40.0).min(520.0);
            let left = (req.width - card_w) / 2.0;
            let top = (req.height - card_h) / 2.0;
            let row = ((y - top - 100.0) / PALETTE_ROW_HEIGHT).floor() as isize;
            if x >= left && x < left + card_w && row >= 0 && (row as usize) < items.len() {
                let i = row as usize;
                let cmd = items[i];
                return Some(build(screen, "src/gui/view/render/overlays.rs",
                    &format!("palette-row-{}", cmd.id), "palette-row", cmd.label, cmd.hint,
                    (left, top + 100.0 + i as f32 * PALETTE_ROW_HEIGHT, card_w, PALETTE_ROW_HEIGHT),
                    "palette-execute", json!({ "selected": i == view.palette_selected.min(items.len().saturating_sub(1)), "hint": cmd.hint })));
            }
            Some(build(screen, "src/gui/view/render/overlays.rs", "command-palette", "modal",
                "Command palette", &view.palette_query, (left, top, card_w, card_h),
                "none", json!({ "query": view.palette_query, "query_filtered_items": items.len() })))
        }
        "help" => {
            let left = (req.width - HELP_WIDTH) / 2.0;
            let top = (req.height - 520.0) / 2.0;
            if x >= left && x < left + HELP_WIDTH && y >= top && y < top + 520.0 {
                let idx = ((y - top - 40.0).max(0.0) / HELP_ROW_HEIGHT) as usize;
                return Some(build(screen, "src/gui/view/render/overlays.rs",
                    &format!("help-row-{}", idx), "help-row", "Keyboard shortcuts", "help",
                    (left, top, HELP_WIDTH, 520.0), "none",
                    json!({ "scroll": view.help_scroll, "row": idx })));
            }
            Some(build(screen, "src/gui/view/render/overlays.rs", "help-overlay", "modal",
                "Keyboard shortcuts", "?", (left, top, HELP_WIDTH, 520.0), "none",
                json!({ "scroll": view.help_scroll })))
        }
        "history" => {
            let left = content_left(g);
            let top = CARD_MARGIN + 1.0;
            let w = req.width - left - CARD_MARGIN - 1.0;
            let visible = view.history_visible();
            let row = ((y - top - 30.0) / 48.0).floor() as isize;
            if x >= left && x < left + w && row >= 0 && (row as usize) < visible.len() {
                let s = &visible[row as usize];
                return Some(build(screen, "src/gui/view/render/transcript.rs",
                    &format!("history-row-{}", shorten(&s.name, 32)), "history-row", &s.name,
                    &s.preview, (left, top + 30.0 + row as f32 * 48.0, w, 48.0), "use-session",
                    json!({ "selected": row as usize == view.history_selected, "messages": s.messages, "file": s.file })));
            }
            Some(build(screen, "src/gui/view/render/transcript.rs", "history-overlay", "overlay",
                "Sessions", &view.history_query, (left, top, w, g.input_top - top), "none",
                json!({ "query": view.history_query, "search": view.history_search, "sessions": visible.len() })))
        }
        "model-picker" => {
            let left = content_left(g);
            let top = CARD_MARGIN + 1.0;
            let w = req.width - left - CARD_MARGIN - 1.0;
            let items = view.model_picker_items();
            let row = ((y - top - 72.0) / 40.0).floor() as isize;
            if x >= left && x < left + w && row >= 0 && (row as usize) < items.len() {
                let choice = &items[row as usize];
                return Some(build(screen, "src/gui/view/render/transcript.rs",
                    &format!("model-choice-{}", choice.label()), "model-choice", &choice.label(),
                    &choice.label(), (left, top + 72.0 + row as f32 * 40.0, w, 40.0),
                    "set-model", json!({ "selected": row as usize == view.model_picker_selected, "primary": choice.primary })));
            }
            Some(build(screen, "src/gui/view/render/transcript.rs", "model-picker", "overlay",
                "Model picker", &view.model_picker_query, (left, top, w, g.input_top - top),
                "none", json!({ "query": view.model_picker_query, "choices": items.len() })))
        }
        _ => None,
    }
}

fn footer_info(req: &InspectRequest, target: super::ClickTarget) -> InspectInfo {
    let view = req.view;
    let g = req.geometry;
    let y = g.footer_top;
    let (left, w, id, label, action, state) = match target {
        super::ClickTarget::InspectButton => (
            prefs::FOOTER_INSPECT_LEFT, prefs::FOOTER_INSPECT_WIDTH, "inspect-toggle",
            "Inspect", "toggle-inspect", json!({ "active": view.inspect_mode })),
        super::ClickTarget::ThemeButton => (
            prefs::FOOTER_THEME_LEFT, prefs::FOOTER_BUTTON_WIDTH, "theme-toggle",
            "Theme toggle", "set-theme", json!({ "theme": view.theme_mode.as_str() })),
        super::ClickTarget::FontSmallerButton => (
            prefs::FOOTER_SMALLER_LEFT, prefs::FOOTER_BUTTON_WIDTH, "font-smaller",
            "Font smaller", "set-font", json!({ "font_size": view.font_size })),
        super::ClickTarget::FontLargerButton => (
            prefs::FOOTER_LARGER_LEFT, prefs::FOOTER_BUTTON_WIDTH, "font-larger",
            "Font larger", "set-font", json!({ "font_size": view.font_size })),
        _ => return build("main", "src/gui/view/render/sidebar.rs", "sidebar-footer", "footer",
            "Sidebar footer", &format!("{} · {}px", view.theme_mode.as_str(), view.font_size),
            (0.0, y, g.sidebar_width, STATUS_HEIGHT), "none",
            json!({ "theme": view.theme_mode.as_str(), "font_size": view.font_size, "inspect_mode": view.inspect_mode })),
    };
    build("main", "src/gui/view/render/sidebar.rs", id, "button", label, label,
        (left, y, w, 20.0), action, state)
}

fn sidebar_info(req: &InspectRequest, target: super::ClickTarget) -> Option<InspectInfo> {
    let view = req.view;
    let g = req.geometry;
    let idx = match target {
        super::ClickTarget::SidebarRow(i) | super::ClickTarget::ToggleCollapse(i)
        | super::ClickTarget::WorkspaceAddAgentButton(i) | super::ClickTarget::AgentMenu(i) => i,
        _ => return None,
    };
    let row = view.rows.get(idx)?;
    match row {
        TreeRow::Workspace { workspace, collapsed, agent_count } => {
            let (id, label, action) = match target {
                super::ClickTarget::ToggleCollapse(_) => (
                    format!("workspace-collapse-{}", workspace.id), "Collapse workspace".to_string(), "toggle-collapse"),
                super::ClickTarget::WorkspaceAddAgentButton(_) => (
                    format!("workspace-add-agent-{}", workspace.id), "Add agent".to_string(), "add-agent"),
                _ => (format!("workspace-{}", workspace.id), workspace.name.clone(), "select-workspace"),
            };
            let h = g.row_height;
            let y = tree_row_top(&view.rows, idx, g.header_height);
            Some(build("main", "src/gui/view/render/sidebar.rs", &id, "workspace-row", &label,
                &workspace.path, (0.0, y, g.sidebar_width, h), action,
                json!({ "collapsed": collapsed, "agent_count": agent_count, "verify": workspace.verify, "path": workspace.path })))
        }
        TreeRow::Agent { agent, depth, waiting, .. } => {
            let queued = view.queued.get(&agent.id).copied().unwrap_or(0);
            let title = format_tree_row_at(row, queued, view.spinner_tick);
            let h = AGENT_ROW_HEIGHT;
            let y = tree_row_top(&view.rows, idx, HEADER_HEIGHT);
            let state = json!({
                "depth": depth, "selected": view.selected == idx, "status": agent.status,
                "profile": agent.profile, "cwd": agent.cwd, "queued": queued,
                "model": crate::profiles::agent_model(agent, &view.model),
                "parent_id": agent.parent_id, "session_file": agent.session_file,
                "pending_question": agent.pending_question, "pending_options": agent.pending_options,
                "pending_approval": agent.pending_approval,
                "waiting": waiting
            });
            if matches!(target, super::ClickTarget::AgentMenu(_)) {
                return Some(build("main", "src/gui/view/render/sidebar.rs",
                    &format!("agent-menu-{}", agent.id), "button", "Agent menu", "⋯",
                    (g.sidebar_width - AGENT_MENU_WIDTH - AGENT_MENU_RIGHT, y,
                        AGENT_MENU_WIDTH, AGENT_ROW_HEIGHT), "open-agent-menu", state));
            }
            Some(build("main", "src/gui/view/render/sidebar.rs", &format!("agent-{}", agent.id),
                "agent-row", &agent.name, &title, (0.0, y, g.sidebar_width, h), "select-agent", state))
        }
        TreeRow::Gap => None,
    }
}

fn empty_state_info(view: &GuiState) -> (Option<String>, Option<String>, String, Vec<String>, Vec<Value>) {
    let agent = view.selected_agent();
    let workspace = view.selected_workspace();
    let cwd = agent.map(|a| a.cwd.as_str())
        .or_else(|| workspace.as_deref().and_then(|id| view.state.workspaces.iter().find(|w| w.id == id))
            .map(|w| w.path.as_str()))
        .unwrap_or("");
    let rows = empty_state_rows(view);
    let skills = rows.iter().find(|(key, _)| key == "Skills")
        .map(|(_, value)| value.split(", ").map(|s| s.split_once(" (")
            .map(|(name, _)| name.to_string()).unwrap_or_else(|| s.to_string())).collect())
        .unwrap_or_default();
    let pairs = rows.into_iter().map(|(key, value)| json!({ "key": key, "value": value })).collect();
    (agent.map(|a| a.id.clone()), agent.map(|a| a.name.clone()), cwd.to_string(), skills, pairs)
}

fn main_info(req: &InspectRequest) -> InspectInfo {
    let view = req.view;
    let g = req.geometry;
    let x = req.x;
    let y = req.y;
    let screen = "main";
    if y >= g.footer_top {
        if x < g.sidebar_width {
            return footer_info(req, prefs::footer_target(x));
        }
        let (left, _, right, _) = status_bar_parts(view);
        let phase = view.selected_agent().and_then(|a| view.phases.get(&a.id).copied()).map(super::phase_label);
        let split = (g.sidebar_width + 5.0 + req.width) / 2.0;
        let is_left = x < split;
        let queued = view.queued_prompts.values().map(|v| v.len()).sum::<usize>();
        let (id, text, state) = if is_left {
            let agent = view.selected_agent();
            let tokens = agent.map(|a| view.history_tokens.get(&a.id).copied().unwrap_or(0)).unwrap_or(0);
            let cwd = agent.map(|a| a.cwd.as_str())
                .or_else(|| view.selected_workspace().and_then(|id| view.state.workspaces.iter().find(|w| w.id == id))
                    .map(|w| w.path.as_str()))
                .unwrap_or("");
            (format!("status-bar-left-{}", view.effective_provider()),
                left, json!({
                    "provider": view.effective_provider(), "model": view.effective_model(),
                    "permission_mode": view.permission_mode, "status": agent.map(|a| a.status.as_str()),
                    "phase": phase,
                    "profile": agent.map(|a| a.profile.as_str()), "context_cap": view.context_cap,
                    "history_tokens": agent.map(|a| view.history_tokens.get(&a.id).copied().unwrap_or(0)),
                    "tokens": tokens, "ctx_percent": context_percent(tokens, view.context_cap),
                    "cwd": cwd, "queued": queued
                }))
        } else {
            ("status-bar-right".to_string(), right.clone(), json!({
                "status_line": view.status_line, "queued": queued,
                "inspect_mode": view.inspect_mode
            }))
        };
        return build(screen, "src/gui/view/render.rs", &id, "status-bar",
            if is_left { "Status bar left" } else { "Status bar right" }, &text,
            (if is_left { g.sidebar_width + 5.0 } else { split }, g.footer_top,
                if is_left { split - g.sidebar_width - 5.0 } else { req.width - split }, STATUS_HEIGHT),
            "none", state);
    }
    if x < g.sidebar_width {
        if y < g.header_height {
            if x >= g.sidebar_width - 30.0 {
                return build(screen, "src/gui/view/render/sidebar.rs", "new-workspace", "button",
                    "New workspace", "+", (g.sidebar_width - 30.0, 0.0, 30.0, g.header_height),
                    "pick-folder", json!({ "workspaces": view.state.workspaces.len() }));
            }
            return build(screen, "src/gui/view/render/sidebar.rs", "sidebar-header", "header",
                "Workspaces", "Workspaces", (0.0, 0.0, g.sidebar_width, g.header_height),
                "none", json!({ "workspaces": view.state.workspaces.len() }));
        }
        let target = hit_test(x, y, g, &view.rows);
        if let Some(info) = sidebar_info(req, target) {
            return info;
        }
        return build(screen, "src/gui/view/render/sidebar.rs", "sidebar", "sidebar",
            "Workspace sidebar", "Workspaces", (0.0, 0.0, g.sidebar_width, g.footer_top),
            "none", json!({ "rows": view.rows.len() }));
    }
    if y >= g.input_top {
        return build(screen, "src/gui/view/render.rs", "prompt-input", "input",
            "Prompt input", &view.input, (content_left(g), g.input_top,
                req.width - content_left(g) - CARD_MARGIN - 1.0, g.footer_top - g.input_top),
            "input", json!({
                "focus": format!("{:?}", view.focus), "slash_open": view.slash_popover_visible(),
                "mention_open": view.mention_popover_visible(),
                "prompt_spawn_child": view.prompt_spawn_child,
                "input_len": view.input.chars().count(),
                "pending_question": view.selected_agent().and_then(|a| a.pending_question.clone()),
                "pending_approval": view.selected_agent().map(|a| a.pending_approval.is_some())
            }));
    }
    let left = content_left(g);
    let w = (req.width - left - CARD_MARGIN - 1.0).max(0.0);
    let content_top = CARD_MARGIN + 1.0;
    if let Some(approval) = view.selected_agent().and_then(|a| a.pending_approval.clone()) {
        if y >= content_top && y < content_top + 150.0 {
            let action = if x > left + w - 140.0 { "deny" } else if x > left + w - 260.0 { "approve" } else { "none" };
            return build(screen, "src/gui/view/render/transcript.rs", "approval-card", "card",
                "Approval card", &format!("{} {}", approval.tool, shorten(&approval.summary, 80)),
                (left, content_top, w, 150.0), action,
                json!({ "tool": approval.tool, "summary": approval.summary,
                    "destructive": super::is_destructive_command(&approval.tool, &approval.summary) }));
        }
    }
    if let Some(question) = view.selected_agent().and_then(|a| a.pending_question.clone()) {
        let options = view.selected_agent().map(|a| a.pending_options.clone()).unwrap_or_default();
        let height = 120.0 + options.len() as f32 * 28.0;
        if y >= content_top && y < content_top + height {
            return build(screen, "src/gui/view/render/transcript.rs", "question-widget", "widget",
                "Question widget", &shorten(&question, 100), (left, content_top, w, height),
                "answer", json!({ "question": question, "options": options, "input": view.input }));
        }
    }
    let lines = view.active_lines().unwrap_or(&[]);
    if lines.is_empty() {
        let (agent, agent_name, cwd, skills, rows) = empty_state_info(view);
        return build(screen, "src/gui/view/render/transcript.rs", "empty-state-panel", "panel",
            "No messages yet", "active configuration", (left, content_top, w, g.input_top - content_top),
            "none", json!({
                "agent": agent, "agent_name": agent_name,
                "workspace": view.selected_workspace(), "cwd": cwd,
                "profile": view.selected_agent().map(|a| a.profile.as_str()).unwrap_or("angel"),
                "model": view.effective_model(), "provider": view.effective_provider(),
                "permission_mode": view.permission_mode, "context_cap": view.context_cap,
                "skills": skills, "rows": rows
            }));
    }
    let bounds = super::transcript_line_bounds(&lines, w, content_top, 20.0, |i| view.is_tool_expanded(i));
    let idx = super::line_at_y(&bounds, y + req.transcript_scroll).unwrap_or(lines.len() - 1);
    let (top, bottom) = bounds[idx];
    let line = &lines[idx];
    let selected = view.selection_range().is_some_and(|(a, b)| idx >= a && idx <= b);
    let matched = if view.search_open { matching_lines(lines, &view.search_query).contains(&idx) } else { false };
    let expanded = view.is_tool_expanded(idx);
    let agent = view.selected_agent();
    let workspace = agent.and_then(|a| view.state.workspaces.iter().find(|w| w.id == a.workspace));
    build(screen, "src/gui/view/render/transcript.rs", &format!("transcript-line-{}", idx),
        "transcript-line", &format!("{:?}", line.kind), &shorten(&line.text, 160),
        (left, top - req.transcript_scroll, w, bottom - top), "none",
        json!({
            "kind": format!("{:?}", line.kind), "index": idx, "selected": selected,
            "search_match": matched, "expanded": expanded,
            "agent": agent.map(|a| a.id.clone()), "agent_name": agent.map(|a| a.name.clone()),
            "workspace": agent.map(|a| a.workspace.clone()), "cwd": agent.map(|a| a.cwd.clone())
                .or_else(|| workspace.map(|w| w.path.clone())).unwrap_or_default(),
            "profile": agent.map(|a| a.profile.clone()).unwrap_or_else(|| "angel".into()),
            "text_len": line.text.chars().count()
        }))
}

pub fn inspect_at(req: &InspectRequest) -> InspectInfo {
    let screen = inspect_screen(req.view);
    if screen == "search" {
        let top = req.geometry.input_top - 28.0;
        if req.y >= top {
            return build(screen, "src/gui/view/render/transcript.rs", "search-bar", "input",
                "Search bar", &req.view.search_query,
                (content_left(req.geometry), top, req.width - content_left(req.geometry) - CARD_MARGIN - 1.0, 28.0),
                "input", json!({ "query": req.view.search_query, "index": req.view.search_index }));
        }
    }
    if let Some(info) = overlay_info(req, screen) {
        return info;
    }
    if screen == "slash" {
        let count = req.view.slash_items().len();
        if let super::ClickTarget::SlashItem(i) = hit_test_slash(req.x, req.y, req.geometry, &req.view.rows, count) {
            let items = req.view.slash_items();
            if let Some(cmd) = items.get(i) {
                let top = req.geometry.input_top - count as f32 * SLASH_ROW_HEIGHT - SLASH_PAD * 2.0;
                return build(screen, "src/gui/view/render/transcript.rs",
                    &format!("slash-item-{}", cmd.name), "slash-item", cmd.name, cmd.description,
                    (req.geometry.sidebar_width + CARD_MARGIN + 1.0 + SLASH_LEFT,
                        top + SLASH_PAD + i as f32 * SLASH_ROW_HEIGHT, SLASH_WIDTH, SLASH_ROW_HEIGHT),
                    "slash-execute", json!({ "selected": i == req.view.slash_selected }));
            }
        }
    }
    if screen == "mention" {
        let items = req.view.mention_items();
        let count = items.len();
        let top = req.geometry.input_top - count as f32 * MENTION_ROW_HEIGHT - SLASH_PAD * 2.0;
        let idx = ((req.y - top - SLASH_PAD) / MENTION_ROW_HEIGHT).floor() as isize;
        if idx >= 0 && (idx as usize) < count {
            let i = idx as usize;
            let label = match &items[i] {
                super::MentionItem::File(p) => p.clone(),
                super::MentionItem::Agent { label } => format!("agent: {}", label),
            };
            return build(screen, "src/gui/view/render/transcript.rs",
                &format!("mention-item-{}", i), "mention-item", &label, &label,
                (req.geometry.sidebar_width + CARD_MARGIN + 1.0 + SLASH_LEFT,
                    top + SLASH_PAD + i as f32 * MENTION_ROW_HEIGHT, SLASH_WIDTH, MENTION_ROW_HEIGHT),
                "mention-accept", json!({ "selected": i == req.view.mention_selected }));
        }
    }
    main_info(req)
}
