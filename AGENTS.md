# AGENTS.md

Budget: this file stays <= 16384 bytes (`wc -c AGENTS.md`). It is injected into every prompt capped at 16 KB, so text past the cap is dropped. Compress before adding; tables beat prose.

## Rules

- Shared Cargo target is mandatory: every worktree uses `/home/ayman/Projects/ordust/target` via checked-in `.cargo/config.toml` (`[build] target-dir`) and its `target` symlink. Never create per-worktree/tmp target dirs (`/tmp/ordust-*-target`). Before running Cargo, verify `readlink -f target` points at the main target.
- Compile budget: `.cargo/config.toml` sets `jobs = 4` on the shared target; keep it. Iterate with targeted tests (`cargo test --test <group> <module>::`) and run full `cargo test` + `cargo build --release` once as the final serial gate on `master`. Worktree workers run ONLY targeted tests (and optional debug `cargo build` with `scripts/screenshot.sh ... target/debug/ordust` for screenshots) and NEVER run `cargo build --release`: the shared target release binary is the user's installed `ordust`, and a worktree release build overwrites it with that branch's code. Only Angel rebuilds release on `master` after merging. Never run heavy Cargo builds from multiple worktrees concurrently and never override `CARGO_TARGET_DIR` away from the shared target.
- No comments in code (`//`, `///`, `/* */`) in `src/` or `tests/`.
- Any source or test file over 500 lines must be split into submodules; keep the public API re-exported from the crate root so `main.rs` and tests keep compiling unchanged.
- Green gate before each commit: `cargo test` exit 0, `cargo build --release` exit 0, `grep -rnE '^\s*(//|/\*|\*)' src tests` empty, every `.rs` file <= 500 lines, and `AGENTS.md` + `README.md` updated.
- Release handoff: when Angel finishes and merges work on `master`, Angel must rebuild the main release binary (`cargo build --release` in `/home/ayman/Projects/ordust`), verify `~/.local/bin/ordust` resolves to the rebuilt `target/release/ordust`, and mention the rebuild in the final report so the user can test immediately with `ordust`.
- Security and state: never touch real `~/.config/ordust` or `~/.local/state/ordust`; tests and scratch state use `/tmp/ordust-scratch` or `/tmp/ordust-*`; config/credential files mode 600; never print secrets; no real API calls in tests (use `tests/common/mod.rs` fake SSE server); no new dependencies unless explicitly requested; bundled Ordo profile/skill markdown under `assets/ordo/` is preloaded (canonical, editable in repo; `~/.agents/skills/ordo-orchestration` and `~/.agents/skills/ordust` are excluded), no dynamic skill discovery.
- Keep `ordust tree` read-only; keep config/key/model resolution pre-alternate-screen.
- UI changes must be verified with rendered screenshots (Wayland `grim`) of each changed element/page, not only unit tests, model checks or greps. Use the shared helper `scripts/screenshot.sh <STATE_DIR> <OUT.png> [BIN]` (absolute path `/home/ayman/Projects/ordust/scripts/screenshot.sh` from worktrees): it starts an isolated headless `cage` compositor (`WLR_BACKENDS=headless`, software `gles2`, private `XDG_RUNTIME_DIR`, no parent Wayland/X11 connection and no `WLR_XWAYLAND`) in a 1920x1080 output, runs `BIN` off-screen against a scratch state/config under `/tmp/ordust-*` (config mode 600), captures with `grim -o HEADLESS-1` once rendered, kills everything, and cleans up. Worktrees must invoke the absolute main helper `/home/ayman/Projects/ordust/scripts/screenshot.sh`. It must never open a window, take focus, or touch the user's live compositor or desktop; never run `hyprctl output create headless`, `hyprctl dispatch`, `cage` on the live display, or `grim` against the user's live compositor; never move/switch the user's workspace, focus, pointer, or windows; never leave windows/processes/headless outputs behind; never touch real user state/config. Inspect the PNG and fix visual defects before commit. For overlay states that need temporary code edits, patch then revert only the temporary block, never `git checkout` files with real changes.

## Overview

Rust CLI + GPUI GUI agent harness streaming OpenAI-compatible chat completions; all agent turns run in-process, no external orchestrator.
Data flow: args/env/config -> config + state dir -> engine loop -> compaction -> streaming request -> event sink -> tool execution -> state and session files.
Bundled `assets/ordo/` holds Ordo core, role profiles and skills, preloaded into every prompt; Ordo state lives under the state dir.
Packaging (B8): `README.md` documents `cargo install --path .`; `scripts/install-desktop.sh` installs `packaging/ordust.desktop` (StartupWMClass=ordust) and `packaging/ordust.svg` under hicolor/scalable/apps.

## Project map

### Source (`src/`)

| Path | Role |
| --- | --- |
| `src/main.rs` | subcommand dispatch |
| `src/lib.rs` | crate constants, re-exports |
| `src/types.rs` | shared data types |
| `src/state.rs` | state persistence, merge |
| `src/config.rs` | config precedence resolution |
| `src/config/credential.rs` | OAuth credential refresh |
| `src/cli.rs` | CLI command dispatch |
| `src/cli/read.rs` | read-only state introspection |
| `src/cli/write.rs` | control IPC, fallback writes |
| `src/control.rs` | control socket protocol |
| `src/control/engine.rs` | control ops on engine |
| `src/diff.rs` | line diff classification |
| `src/pricing.rs` | price parsing, cache-aware cost math |
| `src/image.rs` | image magic-byte detection, header dimensions, base64 encoder and vision part |
| `src/metadata.rs` | `/models` context limit and pricing lookup |
| `src/path.rs` | absolute path resolution for persisted image references |
| `src/profiles.rs` | Ordo profile resolution |
| `src/rebuild.rs` | self-rebuild and re-exec |
| `src/engine.rs` | turn loop, usage accounting |
| `src/engine/events_push.rs` | non-blocking control-socket event forwarder for external runs |
| `src/engine/api.rs` | engine command surface |
| `src/engine/root.rs` | headless root run |
| `src/engine/http.rs` | requests, retries, streaming |
| `src/engine/prompt.rs` | system prompt composition |
| `src/engine/compact.rs` | history compaction, estimates |
| `src/engine/approval.rs` | permission gate, approval waits |
| `src/engine/targets.rs` | provider fallback targets |
| `src/engine/sessions.rs` | session files, export |
| `src/engine/verify.rs` | workspace verify and land |
| `src/engine/workspaces.rs` | worktree, editor, removal |
| `src/tools.rs` | tool execution, truncation |
| `src/tools/policy.rs` | bash edit policy parser |
| `src/tools/search.rs` | grep and glob tools |
| `src/orchestration/mod.rs` | Ordo module re-exports |
| `src/orchestration/cli.rs` | Ordo CLI parsing |
| `src/orchestration/paths.rs` | Ordo state dir layout |
| `src/orchestration/lock.rs` | advisory lock helpers |
| `src/orchestration/registry.rs` | records, validation, liveness |
| `src/orchestration/state_link.rs` | state.json agent cleanup on retire |
| `src/orchestration/brief.rs` | brief validation and writes |
| `src/orchestration/spawn.rs` | spawn and queue promotion |
| `src/orchestration/report.rs` | report header validation |
| `src/orchestration/verify.rs` | acceptance run, cache |
| `src/orchestration/land.rs` | locked land commit flow |
| `src/backtest/mod.rs` | backtest module re-exports |
| `src/backtest/task.rs` | benchmark task objective |
| `src/backtest/runner.rs` | two-arm run driver |
| `src/backtest/metrics.rs` | arm usage, cost parsers |
| `src/backtest/report.rs` | backtest report output |
| `src/gui.rs` | window boot, control bind |
| `src/gui/theme.rs` | dark and light palettes |
| `src/gui/components.rs` | reusable widget builders |
| `src/gui/notify.rs` | desktop notification transitions |
| `src/gui/model.rs` | view-model core state |
| `src/gui/model/action.rs` | UI action enum |
| `src/gui/model/click.rs` | click target resolution |
| `src/gui/model/command_palette.rs` | palette catalog, filtering |
| `src/gui/model/context_menu.rs` | right-click menu state |
| `src/gui/model/controls.rs` | context cap, queue sync |
| `src/gui/model/diff_view.rs` | diff rows, collapse |
| `src/gui/model/display.rs` | markdown, token soft breaks |
| `src/gui/model/empty.rs` | empty-state info rows |
| `src/gui/model/events.rs` | engine event application |
| `src/gui/model/input.rs` | input submit, slash, mention |
| `src/gui/model/input_history.rs` | prompt history, drafts |
| `src/gui/model/inspect.rs` | inspect JSON formatter |
| `src/gui/model/keymap.rs` | single-source keymap |
| `src/gui/model/keys.rs` | key dispatch |
| `src/gui/model/layout.rs` | geometry constants |
| `src/gui/model/mention.rs` | mention search |
| `src/gui/model/message_layout.rs` | row bounds, pixel scroll |
| `src/gui/model/model_picker.rs` | model picker state |
| `src/gui/model/prefs.rs` | UI prefs persistence |
| `src/gui/model/queue.rs` | queued prompt detail |
| `src/gui/model/remove.rs` | agent removal pruning |
| `src/gui/model/search.rs` | transcript match navigation |
| `src/gui/model/selection.rs` | line selection, copy |
| `src/gui/model/sessions.rs` | sessions overlay state |
| `src/gui/model/slash.rs` | slash command catalog |
| `src/gui/model/spinner.rs` | spinner, status glyphs |
| `src/gui/model/title.rs` | window title counts |
| `src/gui/model/tool_ux.rs` | tool previews, approval cards, question widget answers |
| `src/gui/model/transcript.rs` | transcript rows, status bar |
| `src/gui/model/tree.rs` | sidebar tree rows, hit-test |
| `src/gui/model/virtual_window.rs` | visible line window |
| `src/gui/model/workspaces.rs` | workspace prompts, confirm |
| `src/gui/view.rs` | GPUI view shell, timers |
| `src/gui/view/actions.rs` | action side effects |
| `src/gui/view/context_menu.rs` | menu key, pointer dispatch |
| `src/gui/view/control.rs` | control socket drain |
| `src/gui/view/input.rs` | pointer and drop handlers |
| `src/gui/view/inspect.rs` | inspect capture overlay |
| `src/gui/view/reload.rs` | reload request handling |
| `src/gui/view/state.rs` | external stamp polling |
| `src/gui/view/transcript_interaction.rs` | scroll, selectable text |
| `src/gui/view/render.rs` | root render impl |
| `src/gui/view/render/context_menu.rs` | context menu popover |
| `src/gui/view/render/overlays.rs` | palette and help overlays |
| `src/gui/view/render/sidebar.rs` | sidebar rendering |
| `src/gui/view/render/transcript.rs` | transcript rendering |
| `src/gui/view/render/transcript/transcript_rows.rs` | visible transcript rows |

### Tests (`tests/`)

| Path | Role |
| --- | --- |
| `tests/core/main.rs` | core harness entry |
| `tests/engine/main.rs` | engine harness entry |
| `tests/gui/main.rs` | gui harness entry |
| `tests/features/main.rs` | features harness entry |
| `tests/common/mod.rs` | fake SSE server, sinks |
| `tests/config.rs` | precedence, errors, reconciliation |
| `tests/context_prompt.rs` | prompt order, compaction |
| `tests/credential.rs` | credential headers, refresh |
| `tests/compression.rs` | gzip body, fallback |
| `tests/loop.rs` | streaming, tools, turns |
| `tests/pillars.rs` | tool calls, retries, resume |
| `tests/pillars_context.rs` | prompt, compact, context bar |
| `tests/spawn.rs` | child spawn, tree formatting |
| `tests/status_bar.rs` | status bar cells, parsing |
| `tests/tool_budget.rs` | caps, budget rollover |
| `tests/agent_tree.rs` | child spawn, tree, merge |
| `tests/agent_tree/parentwake.rs` | child completion delivery |
| `tests/ask_user.rs` | blocked question, reply |
| `tests/cancel.rs` | turn, bash, blocked cancel |
| `tests/engine.rs` | engine loop, events |
| `tests/hardening.rs` | corrupt state, redaction |
| `tests/image_tool.rs` | image read, magic bytes, base64, vision part, cap, missing path |
| `tests/notifications.rs` | notify-send dedupe |
| `tests/packaging.rs` | desktop, icon, doc refs |
| `tests/permission.rs` | permission modes, approvals |
| `tests/provider_cost.rs` | fallback chain, cost guard |
| `tests/engine/reuse.rs` | agent record reuse on resume |
| `tests/command_palette.rs` | palette filter, help, contrast |
| `tests/design_system.rs` | theme tokens, fonts, prefs |
| `tests/gui_cancel.rs` | gui cancel, remove keys |
| `tests/gui_containment.rs` | soft breaks, width containment |
| `tests/gui_fixes.rs` | gui key, transcript fixes |
| `tests/gui_model.rs` | gui view-model basics |
| `tests/status.rs` | gui status bar usage and badges |
| `tests/gui_model_tree.rs` | sidebar tree view-model |
| `tests/gui_scroll.rs` | scroll bounds, follow |
| `tests/input_ux.rs` | prompt history, mentions |
| `tests/live_events.rs` | event push, reasoning history, GUI model roundtrip |
| `tests/polish.rs` | spinner, virtualization, pricing |
| `tests/live_transcript.rs` | live transcript, model switch |
| `tests/context_menu.rs` | menu, revert, copy |
| `tests/message_display.rs` | row prefixes, pixel scroll |
| `tests/session_features.rs` | session overlay, export |
| `tests/slash_popover.rs` | slash popover behavior |
| `tests/tool_ux.rs` | previews, cards, permission display |
| `tests/verify_land.rs` | verify cache, land flow |
| `tests/workspace_management.rs` | rename, remove, worktree, editor |
| `tests/ws_session_polish.rs` | prefs, removal confirmation |
| `tests/ordo_profiles.rs` | profile resolution, prompt order |
| `tests/ordo_context.rs` | dynamic context cap lookup |
| `tests/ordo_queue.rs` | queued prompt redirect boundaries |
| `tests/ordo_ui.rs` | empty-state rows, hints |
| `tests/diffview.rs` | diff parsing, rendering |
| `tests/toolpolicy.rs` | bash policy, tool routing |
| `tests/features/evolve_ordo.rs` | Ordo CLI behaviors |
| `tests/features/evolve_ordo_hardening.rs` | Ordo concurrency, recovery |
| `tests/features/evolve_ordo_verify.rs` | Ordo verify, land |
| `tests/features/evolve_ordo_retire.rs` | Ordo retire, state link |
| `tests/features/evolve_clipboard.rs` | copy, clipboard behavior |
| `tests/features/evolve_inspect.rs` | inspect payload, toggle |
| `tests/features/evolve_profiles.rs` | bundled markdown provenance |
| `tests/features/evolve_cli.rs` | CLI read, write paths |
| `tests/features/evolve_cli_ipc.rs` | control socket protocol |
| `tests/features/evolve_rebuild.rs` | rebuild, reload helpers |
| `tests/features/evolve_backtest.rs` | backtest CLI, arms |

### Repo files

| Path | Role |
| --- | --- |
| `Cargo.toml` | manifest, four test targets |
| `.cargo/config.toml` | shared target dir, jobs |
| `README.md` | quickstart, feature reference |
| `assets/SYSTEM.md` | bundled top prompt: Environment (dynamic cwd), Tool use policy, guards, limits, evidence rule |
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
| `packaging/ordust.svg` | scalable icon mark |
| `scripts/install-desktop.sh` | installs desktop file, icon |
| `scripts/screenshot.sh` | headless screenshot capture |
| `scripts/smoke.sh` | smoke run helper |

## Invariants

- Prompt order: `## Environment` (bundled `assets/SYSTEM.md` with dynamic cwd, includes Tool use policy and guards), base, Ordo skill, Ordo agents, Skill: ordust, role profile, profile skills, workspace prompt, `## Project AGENTS.md`; 16 KB cap, missing files skipped; bundled only, no SYSTEM.md override path.
- Config precedence: CLI flag > env > JSON config > default; config errors exit before any window is created.
- Shared Cargo target with `jobs = 4`; only `master` rebuilds the release binary, worktrees run targeted tests only.
- Tests: `autotests = false`; harnesses `core`, `engine`, `gui`, `features` include test files as modules, so names are module-qualified.
- Ordo state: `<state_dir>/ordo/` holds registry, lock files, briefs, out, logs, pending, verify cache.
- `ordust rebuild` replaces the binary and `ordust reload` re-execs the GUI; Rust cannot hot-patch memory, state survives re-exec.
- Scratch only: `/tmp/ordust-scratch` or `/tmp/ordust-*`; never touch real `~/.config/ordust`, `~/.local/state/ordust` or `~/.local/share`.
- Bundled `assets/ordo/` markdown is canonical and preloaded; `~/.agents` Ordo core and skill overrides are ignored, local profiles override via `.ordust/agents`.
- Model: `Agent.model` > profile frontmatter `models:` (strip `provider/` and `:level`) > `config.model` via `profiles::agent_model`.
- Tool results bounded by `tool_output_cap` (default/hard max 51200 bytes) plus 2000 lines, with omitted-byte markers.
- Streaming UX: `ThinkingDelta`/`ToolOutput`/`Phase` ephemeral; thinking/output rows replace on ToolResult/Done; status bar working -> phases, ctx bar removed (`ctx N/M (P%)` stays).
- Harness: null stdin shells; submit refuses external working; fake-agent watchdog 120s.
