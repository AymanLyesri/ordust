# AGENTS.md

## Architecture

ordust is a Rust CLI + TUI agent harness that talks directly to an OpenAI-compatible streaming chat completions endpoint. No external orchestrator; all agent turns run in-process threads.

Module map (`src/`):
- `main.rs`: subcommand dispatch. Bare `ordust` and `ordust tui [...]` both boot the TUI; `ordust run [...]` runs one headless root turn reading its brief from stdin; `ordust tree [--state-dir DIR]` prints the agent tree read-only. `-h`/`--help` prints usage without terminal init.
- `config.rs`: `parse_args` (CLI flag overrides) and `resolve` (config precedence, validation including custom request `headers`, system prompt file read); `USAGE` text. Called before `tui_main`, so config errors never enter the alternate screen.
- `lib.rs`: constants (`DEFAULT_BASE_URL`, `DEFAULT_CONTEXT_CAP`, `DEFAULT_MAX_TURNS`, `MAX_CHILDREN`, `MAX_DEPTH`), module declarations, and crate-root re-exports of the public API from `types`, `state`, `engine`, `tools`, `tui`.
- `types.rs`: `Config`, `Message`, `ToolCall`, `FunctionCall`, `Agent`, `Workspace`, `State`, `Runtime`, `EngineEvent`, `EventSink`, `IoEventSink`, `ChannelEventSink`, `StderrWriter`, internal `AgentCtx`/`StreamResult`.
- `state.rs`: state persistence (`state.json`, atomic temp-file rename), `default_state_dir`, `load_state`, `save_state`, `reconcile_stale_status`, `ensure_workspace`, `format_tree`, `new_agent`, `set_status`, `append_session`. Session history is JSONL snapshots under `sessions/<agent_id>.jsonl` (last valid line wins).
- `engine.rs`: `Engine` (per-agent prompt queue, background turn threads, `submit`, `is_active`, `queued_counts`), `run_loop`, `run_root`, `create_workspace`, `run_agent_turn`, `run_agent`, `agent_loop`, `trim_history`, `request`, `parse_sse`, `tool_schemas`. `reconcile_stale_status` resets agents left `working` by a previous process to `idle` on run/TUI start; `tree` never writes state.
- `tools.rs`: `execute_tool` (`bash`, `read`, `write`, `edit`, `spawn_agent`), `tool_spawn_agent` (child limits: `MAX_CHILDREN`, `MAX_DEPTH`), `tool_bash`, `truncate`.
- `tui.rs`: `TuiState`, `handle_key`, `apply_event`, `tui_main`, `tui_loop`, `render`. `tui/view.rs`: `TreeRow`, `TranscriptKind`, `TranscriptLine`, tree rows, transcript conversion, `status_glyph`, `shorten`.

Data flow:
`CLI args + env + config JSON -> Config + state_dir -> Engine / run_root -> agent_loop -> ureq streaming POST -> parse_sse -> EventSink (IoEventSink headless, ChannelEventSink TUI) -> execute_tool -> state.json + sessions JSONL`.

TUI loop (`tui_loop`): 50 ms `event::poll`; `handle_key` produces `Action` (Quit / Redraw / Submit / NewWorkspace); `engine.submit` starts or queues a turn per agent; channel events update `transcripts` and `status_line`; `view.sync_queued(engine.queued_counts())` feeds sidebar "N queued"; `view.render` draws sidebar tree, selected agent transcript, input line, and footer (`model: <model> | HELP`). Keybindings: `Tab` focus, `Up`/`Down`/`j`/`k` move, `PgUp`/`PgDn` scroll, `w` new workspace, `Enter` submit, `Esc` cancel, `q`/`Ctrl-C` quit.

Config precedence (every field): CLI flag > environment (`OPENAI_BASE_URL`, `OPENAI_API_KEY`, `ORDUST_MODEL`, `ORDUST_STATE_DIR`) > JSON config at `${ORDUST_CONFIG:-~/.config/ordust/config.json}` > built-in default. JSON keys: `base_url`, `api_key`, `model`, `system_prompt_file`, `context_cap`, `max_turns`, `state_dir`, `headers` (object of string -> string, sent on every model request; configured headers win on conflict). Missing key/model errors name both the env var and the config file path; bad config JSON or non-positive `context_cap`/`max_turns` exits nonzero.

Testing (`tests/`):
- `config.rs`: precedence, error messages, pre-TUI no-alt-screen, bare `ordust`, stale reconciliation + read-only `tree`. Resolves with explicit env maps and invokes `CARGO_BIN_EXE_ordust`.
- `loop.rs`: `FakeServer` local TCP SSE server + `VecSink` for streamed text, tool schemas, errors, `context_cap`, `max_turns`.
- `spawn.rs`: child agent spawning, state/session files, depth/child caps, tree formatting.
- `tui.rs`: `FakeServer` + `TestBackend` buffer assertions for tree rows, transcript, queued counts, error lines, footer model, key actions.
All tests point `ORDUST_CONFIG` and `ORDUST_STATE_DIR` at `/tmp/ordust-scratch`; never write the real `~/.config/ordust` or `~/.local/state/ordust`.

## Rules

- No comments in code (`//`, `///`, `/* */`) in `src/` or `tests/`.
- Any source or test file over 500 lines must be split into submodules; keep the public API re-exported from the crate root so `main.rs` and tests keep compiling unchanged.
- Green gate before commit: `cargo test` and `cargo build --release`, plus `grep -rnE '^\s*(//|/\*|\*)' src tests` empty and every `.rs` file <= 500 lines.
- Keep `ordust tree` read-only; keep config/key/model resolution pre-alternate-screen.
- No new dependencies unless explicitly requested; no real API calls in tests.
