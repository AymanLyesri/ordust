# AGENTS.md

## Architecture

ordust is a Rust CLI + GPUI GUI agent harness that talks directly to an OpenAI-compatible streaming chat completions endpoint. No external orchestrator; all agent turns run in-process threads.

Module map (`src/`):
- `main.rs`: subcommand dispatch. Bare `ordust` and `ordust gui [...]` both boot the GPUI window; `ordust run [...]` runs one headless root turn reading its brief from stdin; `ordust tree [--state-dir DIR]` prints the agent tree read-only. `-h`/`--help` prints usage without window creation.
- `config.rs`: `parse_args` (CLI flag overrides) and `resolve` (config precedence, validation including custom request `headers`, system prompt file read); `USAGE` text. Called before `gui_main`, so config errors exit before a window is created.
- `lib.rs`: constants (`DEFAULT_BASE_URL`, `DEFAULT_CONTEXT_CAP`, `DEFAULT_MAX_TURNS`, `MAX_CHILDREN`, `MAX_DEPTH`), module declarations, and crate-root re-exports of the public API from `types`, `state`, `engine`, `tools`, `gui`.
- `types.rs`: `Config`, `Message`, `ToolCall`, `FunctionCall`, `Agent`, `Workspace`, `State`, `Runtime`, `EngineEvent`, `EventSink`, `IoEventSink`, `ChannelEventSink`, `StderrWriter`, internal `AgentCtx`/`StreamResult`.
- `state.rs`: state persistence (`state.json`, atomic temp-file rename), `default_state_dir`, `load_state`, `save_state`, `reconcile_stale_status`, `ensure_workspace`, `format_tree`, `new_agent`, `set_status`, `append_session`. Session history is JSONL snapshots under `sessions/<agent_id>.jsonl` (last valid line wins).
- `engine.rs`: `Engine` (per-agent prompt queue, background turn threads, `submit`, `is_active`, `queued_counts`), `run_loop`, `run_root`, `create_workspace`, `run_agent_turn`, `run_agent`, `agent_loop`, `trim_history`, `request`, `parse_sse`, `tool_schemas`. `reconcile_stale_status` resets agents left `working` by a previous process to `idle` on run/GUI start; `tree` never writes state.
- `tools.rs`: `execute_tool` (`bash`, `read`, `write`, `edit`, `spawn_agent`), `tool_spawn_agent` (child limits: `MAX_CHILDREN`, `MAX_DEPTH`), `tool_bash`, `truncate`.
- `gui.rs`: `gui_main` (gpui_platform app, `gpui_component::init`, dark near-black theme override, window titled "ordust", quit-on-window-close). `gui/model.rs`: pure view-model core (`GuiState` with collapse set, `auto_follow`, `history_tokens`, `context_cap`, input/new-workspace/key/scroll flow, `Focus`, `ClickTarget`, `LayoutGeometry`, `Action`, `KeyInput`, `HELP`, layout constants). `gui/model/tree.rs`: `TreeRow` (workspace with `collapsed` + `agent_count`, agent with `depth`), `tree_rows`, `format_tree_row`, `status_glyph`, `needs_attention`, `hit_test`. `gui/model/transcript.rs`: `TranscriptKind`, `TranscriptLine`, `messages_to_lines`, `context_tokens`, `shorten`, `compact_path`, `status_bar_text`. `gui/view.rs`: `GuiView` (`Focusable`, palette, channel drain, key/click/scroll handlers, auto-follow scroll offset). `gui/view/render.rs`: `Render` impl, collapsible sidebar with tree guides/status dots/badges, rounded transcript card with header and monospace blocks, input row, single-line status bar.

Data flow:
`CLI args + env + config JSON -> Config + state_dir -> Engine / run_root -> agent_loop -> ureq streaming POST -> parse_sse -> EventSink (IoEventSink headless, ChannelEventSink GUI) -> execute_tool -> state.json + sessions JSONL`.

GUI (`GuiView` + `GuiState`): dark near-black palette with subtle 1 px borders and rounded highlights. 300 px full-height left sidebar titled "Workspaces" with a "+" button, collapsible workspace rows (arrow click or `Left`/`Right`, status dot, compact path, agent count, "needs you"/"error" badge), and indented agent trees with guides, status glyph/dot/color, "N queued" and attention badges. A 1 px vertical separator divides it from the content column: a rounded bordered card with header line (selected agent, status, model, cwd), monospace wrapped transcript with tool/error blocks and scrollbar, and a single-line input at the bottom of the card; below the input, a single-line status bar inside the content column shows model, status, `ctx <tokens>/<cap>`, queued count and compact cwd (never under the sidebar). A 50 ms timer on the GPUI foreground drains `ChannelEventSink` events, refreshes state and `sync_queued(engine.queued_counts())`. `auto_follow` sticks to newest output unless the user scrolls up; returning to the bottom re-engages it. `hit_test` maps pointer coordinates to `ClickTarget` (arrow toggle, sidebar row, "+" new-workspace button, input, content) against the currently visible rows; clicking a workspace row focuses it and selects its first agent (when expanded), clicking an agent row selects it, clicking the input focuses input, wheel over the transcript scrolls it (bounded by transcript length). Keybindings: `Tab` focus, `Left`/`Right` collapse/expand, `Up`/`Down`/`j`/`k` move, `PgUp`/`PgDn` scroll, `w` or `+` new workspace typed path (default cwd), `Enter` submit, `Esc` cancel, `q` (sidebar focused) / `Ctrl-C` quit, window close quits.

Config precedence (every field): CLI flag > environment (`OPENAI_BASE_URL`, `OPENAI_API_KEY`, `ORDUST_MODEL`, `ORDUST_STATE_DIR`) > JSON config at `${ORDUST_CONFIG:-~/.config/ordust/config.json}` > built-in default. JSON keys: `base_url`, `api_key`, `model`, `system_prompt_file`, `context_cap`, `max_turns`, `state_dir`, `headers` (object of string -> string, sent on every model request; configured headers win on conflict). Missing key/model errors name both the env var and the config file path; bad config JSON or non-positive `context_cap`/`max_turns` exits nonzero.

Testing (`tests/`):
- `config.rs`: precedence, error messages, config errors exit before window creation, bare `ordust`, stale reconciliation + read-only `tree`. Resolves with explicit env maps and invokes `CARGO_BIN_EXE_ordust`.
- `loop.rs`: `FakeServer` local TCP SSE server + `VecSink` for streamed text, tool schemas, errors, `context_cap`, `max_turns`.
- `spawn.rs`: child agent spawning, state/session files, depth/child caps, tree formatting.
- `engine.rs`: `FakeServer` + engine-level tests (queued prompt boundary, engine events, session context on continue, new workspace helper, channel sink, stale reconciliation).
- `gui_model.rs`: pure GUI view-model tests for sidebar rows/status/queued/attention, collapse/expand and hit-testing of visible/arrow rows, input/new-workspace/Esc flow, transcript lines and context tokens, auto-follow scroll state, status-bar text, key navigation and bounded scroll.
All tests point `ORDUST_CONFIG` and `ORDUST_STATE_DIR` at `/tmp/ordust-scratch`; never write the real `~/.config/ordust` or `~/.local/state/ordust`.

## Rules

- No comments in code (`//`, `///`, `/* */`) in `src/` or `tests/`.
- Any source or test file over 500 lines must be split into submodules; keep the public API re-exported from the crate root so `main.rs` and tests keep compiling unchanged.
- Green gate before commit: `cargo test` and `cargo build --release`, plus `grep -rnE '^\s*(//|/\*|\*)' src tests` empty and every `.rs` file <= 500 lines.
- Keep `ordust tree` read-only; keep config/key/model resolution pre-alternate-screen.
- No new dependencies unless explicitly requested; no real API calls in tests.
