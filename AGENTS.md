# AGENTS.md

_Budget: <= 16384 bytes (`wc -c AGENTS.md`); text past 16 KB is dropped from every prompt. Compress before adding; no table padding._

## Rules

- Shared Cargo target: every worktree uses `/home/ayman/Projects/ordust/target` (`.cargo/config.toml` `[build] target-dir` + `target` symlink; `readlink -f target` before running Cargo). Never per-worktree/tmp targets, never override `CARGO_TARGET_DIR`.
- Compile budget: `jobs = 4`; iterate with targeted tests (`cargo test --test <group> <module>::`), run full `cargo test` + `cargo build --release` once as the serial gate on `master`. Worktrees run only targeted tests and never `cargo build --release` (that is the user's installed binary). Only Angel rebuilds release on `master`.
- No comments (`//`, `///`, `/* */`) in `src/` or `tests/`. Any `.rs` over 500 lines must be split into submodules; re-export the public API from the crate root.
- Green gate before each commit: `cargo test` 0, `cargo build --release` 0 (master), `grep -rnE '^\s*(//|/\*|\*)' src tests` empty, every `.rs` <= 500 lines, `AGENTS.md` + `README.md` updated.
- Release handoff: Angel rebuilds `cargo build --release` on `master`, verifies `~/.local/bin/ordust` resolves to the rebuilt `target/release/ordust`, and says so in the report.
- Security and state: never touch real `~/.config/ordust` or `~/.local/state/ordust`; tests/scratch use `/tmp/ordust-*`; config/credential files mode 600; never print secrets; no real API calls in tests (fake SSE server in `tests/common/mod.rs`); no new dependencies unless asked; bundled `assets/ordo/` markdown is canonical (no dynamic skill discovery; `~/.agents` Ordo core/skill overrides excluded).
- Keep `ordust tree` read-only; resolve config/key/model before the alternate screen.
- UI changes need rendered screenshots (`grim`), not tests/greps: `scripts/screenshot.sh <STATE_DIR> <OUT.png> [BIN]` (absolute path from worktrees) runs an isolated headless `cage` (`WLR_BACKENDS=headless`, software `gles2`, private `XDG_RUNTIME_DIR`, 1920x1080, config mode 600), captures once rendered, and cleans up. Never touch the live compositor/desktop/workspace; never leave processes behind; inspect the PNG and fix defects before commit.

## Overview

Rust CLI + GPUI GUI agent harness streaming OpenAI-compatible chat completions; all turns run in-process (`ordust run` is also a headless root process for Ordo workers).
Data flow: args/env/config -> config + state dir -> engine loop -> compaction -> streaming request -> event sink -> tool execution -> state and session files.
Bundled `assets/SYSTEM.md` is the top prompt section (Environment with dynamic cwd, tool policy, guards, limits, evidence rule); `assets/ordo/` holds Ordo core, roles and skills, preloaded into every prompt; Ordo state lives under the state dir.
Packaging (B8): `README.md` documents `cargo install --path .`; `scripts/install-desktop.sh` installs `packaging/ordust.desktop` (StartupWMClass=ordust) and `packaging/ordust.svg` under hicolor/scalable/apps.

## Project map

### Source (`src/`)

| Path | Role |
| --- | --- |
| `src/main.rs` | subcommand dispatch |
| `src/lib.rs` | crate constants, re-exports |
| `src/types.rs` | shared data types (`Message` has `reasoning`/`images`, `for_provider` strips them) |
| `src/state.rs` | state persistence, merge, `reusable_agent`, `agent_run_alive` |
| `src/config.rs` | config precedence |
| `src/config/credential.rs` | OAuth credential refresh |
| `src/cli.rs` | CLI dispatch |
| `src/cli/read.rs` | read-only introspection |
| `src/cli/write.rs` | control IPC, fallback writes |
| `src/control.rs` | control socket protocol |
| `src/control/engine.rs` | control ops on engine |
| `src/diff.rs` | line diff classification |
| `src/pricing.rs` | price parsing, cache-aware cost |
| `src/image.rs` | image detect, dimensions, base64, vision part, 5 MB cap |
| `src/metadata.rs` | `/models` context limit and pricing |
| `src/path.rs` | absolute path resolution for image references |
| `src/profiles.rs` | bundled asset + profile resolution |
| `src/rebuild.rs` | self-rebuild, reload, re-exec |
| `src/engine.rs` | turn loop, usage accounting, loop guard |
| `src/engine/events_push.rs` | non-blocking event forwarder over control socket |
| `src/engine/api.rs` | engine command surface |
| `src/engine/root.rs` | headless root run, agent record reuse |
| `src/engine/http.rs` | requests, retries, SSE, gzip, reasoning capture |
| `src/engine/prompt.rs` | system prompt composition |
| `src/engine/compact.rs` | history compaction, token estimates |
| `src/engine/approval.rs` | permission gate, approvals |
| `src/engine/targets.rs` | provider fallback targets |
| `src/engine/sessions.rs` | session files, export, archive |
| `src/engine/verify.rs` | workspace verify and land |
| `src/engine/workspaces.rs` | worktree, editor, removal |
| `src/tools.rs` | tool execution, truncation |
| `src/tools/policy.rs` | bash edit policy parser |
| `src/tools/search.rs` | grep and glob |
| `src/orchestration/mod.rs` | Ordo re-exports |
| `src/orchestration/cli.rs` | Ordo CLI parsing |
| `src/orchestration/paths.rs` | Ordo state layout |
| `src/orchestration/lock.rs` | advisory locks |
| `src/orchestration/registry.rs` | records, validation, pid/cmdline liveness |
| `src/orchestration/state_link.rs` | removes agent records on retire |
| `src/orchestration/brief.rs` | brief validation and writes |
| `src/orchestration/spawn.rs` | spawn and queue promotion |
| `src/orchestration/report.rs` | report header validation |
| `src/orchestration/verify.rs` | acceptance run, cache |
| `src/orchestration/land.rs` | locked land commit |
| `src/backtest/mod.rs` | backtest re-exports |
| `src/backtest/task.rs` | benchmark task objective |
| `src/backtest/runner.rs` | two-arm run driver |
| `src/backtest/metrics.rs` | arm usage, cost parsers |
| `src/backtest/report.rs` | backtest report output |
| `src/gui.rs` | window boot, control bind |
| `src/gui/theme.rs` | dark and light palettes |
| `src/gui/components.rs` | widget builders |
| `src/gui/notify.rs` | notification transitions |
| `src/gui/model.rs` | view-model core state |
| `src/gui/model/action.rs` | UI action enum |
| `src/gui/model/click.rs` | click target resolution |
| `src/gui/model/command_palette.rs` | palette catalog |
| `src/gui/model/context_menu.rs` | right-click menu state |
| `src/gui/model/controls.rs` | context cap, queue sync |
| `src/gui/model/diff_view.rs` | diff rows, diff collapse plan |
| `src/gui/model/display.rs` | markdown, soft breaks |
| `src/gui/model/empty.rs` | empty-state rows |
| `src/gui/model/events.rs` | engine event application |
| `src/gui/model/input.rs` | submit, slash, mention |
| `src/gui/model/input_history.rs` | prompt history, drafts |
| `src/gui/model/inspect.rs` | inspect JSON |
| `src/gui/model/keymap.rs` | single-source keymap |
| `src/gui/model/keys.rs` | key dispatch |
| `src/gui/model/layout.rs` | geometry constants |
| `src/gui/model/mention.rs` | mention search |
| `src/gui/model/message_layout.rs` | row bounds, band math |
| `src/gui/model/model_picker.rs` | model picker state |
| `src/gui/model/prefs.rs` | UI prefs |
| `src/gui/model/queue.rs` | queued prompt detail |
| `src/gui/model/remove.rs` | agent removal pruning |
| `src/gui/model/search.rs` | transcript match navigation |
| `src/gui/model/selection.rs` | selection, copy |
| `src/gui/model/sessions.rs` | sessions overlay state |
| `src/gui/model/slash.rs` | slash command catalog |
| `src/gui/model/spinner.rs` | spinner, status glyphs |
| `src/gui/model/title.rs` | window title counts |
| `src/gui/model/tool_ux.rs` | tool previews, cards, question answers |
| `src/gui/model/transcript.rs` | transcript rows, status bar |
| `src/gui/model/tree.rs` | sidebar tree rows, hit-test |
| `src/gui/model/virtual_window.rs` | visible line window |
| `src/gui/model/workspaces.rs` | workspace prompts, confirm |
| `src/gui/view.rs` | GPUI view shell, timers |
| `src/gui/view/actions.rs` | action side effects |
| `src/gui/view/context_menu.rs` | menu key/pointer dispatch |
| `src/gui/view/control.rs` | control socket drain, event op |
| `src/gui/view/input.rs` | pointer and drop handlers |
| `src/gui/view/inspect.rs` | inspect capture overlay |
| `src/gui/view/reload.rs` | reload request handling |
| `src/gui/view/state.rs` | external stamp polling |
| `src/gui/view/transcript_interaction.rs` | scroll, selectable text |
| `src/gui/view/render.rs` | root render impl |
| `src/gui/view/render/context_menu.rs` | context menu popover |
| `src/gui/view/render/overlays.rs` | palette and help overlays |
| `src/gui/view/render/sidebar.rs` | sidebar rendering |
| `src/gui/view/render/transcript.rs` | transcript rendering, question widget |
| `src/gui/view/render/transcript/transcript_rows.rs` | visible transcript rows |

### Tests (`tests/`)

| Path | Role |
| --- | --- |
| `tests/core/main.rs` | core harness entry |
| `tests/engine/main.rs` | engine harness entry |
| `tests/gui/main.rs` | gui harness entry |
| `tests/features/main.rs` | features harness entry |
| `tests/common/mod.rs` | fake SSE server, sinks |
| `tests/config.rs` | precedence, errors |
| `tests/context_prompt.rs` | prompt order, compaction |
| `tests/credential.rs` | credential headers, refresh |
| `tests/compression.rs` | gzip body, fallback |
| `tests/loop.rs` | streaming, tools, turns |
| `tests/pillars.rs` | tool calls, retries, resume |
| `tests/pillars_context.rs` | prompt, compact, context bar |
| `tests/spawn.rs` | child spawn, tree formatting |
| `tests/status_bar.rs` | status bar cells |
| `tests/tool_budget.rs` | tool output caps |
| `tests/agent_tree.rs` | child spawn, tree, merge |
| `tests/agent_tree/parentwake.rs` | child completion delivery |
| `tests/ask_user.rs` | blocked question, options, reply |
| `tests/cancel.rs` | turn, bash, blocked cancel |
| `tests/engine.rs` | engine loop, events |
| `tests/hardening.rs` | corrupt state, redaction |
| `tests/image_tool.rs` | image read, magic bytes, vision part |
| `tests/notifications.rs` | notify-send dedupe |
| `tests/packaging.rs` | desktop, icon, doc refs |
| `tests/permission.rs` | permission modes, approvals |
| `tests/provider_cost.rs` | fallback chain, cost guard |
| `tests/engine/reuse.rs` | agent record reuse, liveness |
| `tests/command_palette.rs` | palette filter, contrast |
| `tests/design_system.rs` | theme tokens, prefs |
| `tests/gui_cancel.rs` | gui cancel, remove keys |
| `tests/gui_containment.rs` | soft breaks, containment |
| `tests/gui_fixes.rs` | gui key, transcript fixes |
| `tests/gui_model.rs` | gui view-model basics |
| `tests/status.rs` | gui status bar usage, badges |
| `tests/gui_model_tree.rs` | sidebar tree view-model |
| `tests/gui_scroll.rs` | scroll bounds, follow |
| `tests/input_ux.rs` | prompt history, mentions |
| `tests/live_events.rs` | event push, reasoning history |
| `tests/polish.rs` | spinner, virtualization, pricing |
| `tests/live_transcript.rs` | live transcript, model switch |
| `tests/context_menu.rs` | menu, revert, copy |
| `tests/message_display.rs` | row prefixes, pixel scroll |
| `tests/session_features.rs` | session overlay, export |
| `tests/slash_popover.rs` | slash popover, /reload |
| `tests/tool_ux.rs` | previews, cards, permission display |
| `tests/verify_land.rs` | verify cache, land flow |
| `tests/workspace_management.rs` | rename, remove, worktree, editor |
| `tests/ws_session_polish.rs` | prefs, removal confirmation |
| `tests/ordo_profiles.rs` | profile resolution, bundled assets |
| `tests/ordo_context.rs` | dynamic context cap, /models pricing |
| `tests/ordo_queue.rs` | queued prompt redirect |
| `tests/ordo_ui.rs` | empty-state rows |
| `tests/diffview.rs` | diff parsing, rendering |
| `tests/toolpolicy.rs` | bash policy, tool routing |
| `tests/features/evolve_ordo.rs` | Ordo CLI behaviors |
| `tests/features/evolve_ordo_hardening.rs` | Ordo concurrency, recovery |
| `tests/features/evolve_ordo_verify.rs` | Ordo verify, land |
| `tests/features/evolve_ordo_retire.rs` | Ordo retire, state link |
| `tests/features/evolve_clipboard.rs` | copy, clipboard |
| `tests/features/evolve_inspect.rs` | inspect payload, toggle |
| `tests/features/evolve_profiles.rs` | bundled markdown provenance |
| `tests/features/evolve_cli.rs` | CLI read/write paths |
| `tests/features/evolve_cli_ipc.rs` | control socket protocol |
| `tests/features/evolve_rebuild.rs` | rebuild, reload helpers |
| `tests/features/evolve_backtest.rs` | backtest CLI, arms |

### Repo files

| Path | Role |
| --- | --- |
| `Cargo.toml` | manifest, four test targets |
| `.cargo/config.toml` | shared target dir, jobs |
| `README.md` | quickstart, feature reference |
| `assets/SYSTEM.md` | bundled top prompt (embedded, no override) |
| `assets/ordo/SKILL.md` | bundled Ordo core |
| `assets/ordo/AGENTS.md` | bundled Ordo layout reference |
| `assets/ordo/agents/angel.md` | angel role profile |
| `assets/ordo/agents/foreman.md` | foreman role profile |
| `assets/ordo/agents/planner.md` | planner role profile |
| `assets/ordo/agents/researcher.md` | researcher role profile |
| `assets/ordo/agents/reviewer.md` | reviewer role profile |
| `assets/ordo/agents/scout.md` | scout role profile |
| `assets/ordo/agents/worker.md` | worker role profile |
| `assets/ordo/skills/ordust/SKILL.md` | universal harness skill |
| `assets/ordo/skills/ponytail/SKILL.md` | minimal-change skill |
| `assets/benchmark/page.md` | bundled backtest task |
| `packaging/ordust.desktop` | desktop entry |
| `packaging/ordust.svg` | scalable icon |
| `scripts/install-desktop.sh` | installs desktop file, icon |
| `scripts/screenshot.sh` | headless screenshot capture |
| `scripts/smoke.sh` | smoke run helper |

## Invariants

- Prompt order: `assets/SYSTEM.md` first (`## Environment` with injected `{{CWD}}`, tool policy, guards, limits, evidence rule), then base prompt, Ordo skill, Ordo agents, Skill: ordust, role profile, profile skills, workspace prompt, `## Project AGENTS.md`; 16 KB cap per section, missing files skipped; SYSTEM.md is bundled only, no override path.
- Tool-use policy text lives in `assets/SYSTEM.md`, not Rust; `src/engine/prompt.rs` only composes sections.
- Config precedence: CLI flag > env > JSON config > default; unknown JSON keys ignored; errors exit before any window. `max_session_tokens` (default 1M, `0` unlimited) rolls the session file over before a request; compaction and `tool_output_cap` also bound context.
- Shared target `jobs = 4`; only `master` rebuilds release; worktrees run targeted tests.
- Tests: `autotests = false`; harnesses `core`, `engine`, `gui`, `features` include files as modules (names are module-qualified); `packaging::agents_module_map_and_test_list_reference_existing_files` requires every `.rs` basename to appear here.
- Ordo state: `<state_dir>/ordo/` holds registry, locks, briefs, out, logs, pending, verify cache. `retire` also removes the family's agent records from `state.json` (keeps a live run's record), leaving registry and session files.
- Agent identity: one record per family; a resumed `ordust run` reuses the existing non-active record (same id/session) instead of creating a new one; liveness is cmdline-verified (`registry::pid_matches`), not bare pid.
- Events: external runs forward `EngineEvent`s to the live GUI over `control.sock` (op `event`, non-blocking, coalesced, dropped when no GUI); reasoning persists on `Message.reasoning` and never goes back to the provider (`Message::for_provider` strips `reasoning`/`images`, re-expands `images` to vision parts).
- `ordust rebuild` replaces the binary; `ordust reload` (or `/reload` slash command) re-execs the GUI when idle (`--force` interrupts); Rust cannot hot-patch process memory, so state survives by re-exec.
- Scratch only: `/tmp/ordust-scratch` or `/tmp/ordust-*`; never touch real `~/.config/ordust`, `~/.local/state/ordust`, `~/.local/share`.
- Model: `Agent.model` > profile frontmatter `models:` (strip `provider/` and `:level`) > `config.model`.
- Tool results bounded by `tool_output_cap` (default/hard max 51200 bytes) plus 2000 lines; tool-loop guard fails the turn on 3 identical consecutive calls.
- Harness: null stdin shells; submit refuses external working agents; fake-agent watchdog 120s.
