---
name: ordust
description: "Universal ordust harness reference: communicate with, operate and modify ordust."
---

# ordust

## What it is

`ordust` is a Rust CLI + GPUI GUI agent harness: direct OpenAI-compatible streaming chat completions, in-process agent threads, Ordo profiles/skills bundled under `assets/ordo/`, and a live GUI with a Unix-socket control plane. `ordust` / `ordust gui` opens the window; `ordust run` runs one headless root turn (message on stdin); `ordo agent ...` (also `ordust ordo agent ...`) manipulates the agent tree. `--help` lists commands.

## Communicate and operate

- Read-only (no key/model, no state writes): `ordust tree`, `sessions`, `messages [--limit N]`, `workspaces`, `agents`, `info`, `profiles`; `--json`, `--state-dir DIR`.
- Write commands `send`, `profile`, `model`, `workspace add|rename|remove`, `session new|use|rename|delete` use the live GUI over `<state_dir>/control.sock` (`<state_dir>/instance.json`). `send` fails without a GUI; others fall back safely.
- Ordo: `ordo agent <actor-ref> spawn|message|pause|resume|retire ...`, `ordo agent list [--json]`; refs are `<name>:<NN>`. See `assets/ordo/SKILL.md`.
- Self-modification: `ordust rebuild [--debug] [--reload]` builds via cargo; `ordust reload [--force]` re-execs the GUI preserving state/prefs (no hot-patch). Overrides: `ORDUST_CARGO_BIN`, `ORDUST_SOURCE_DIR`, `ORDUST_RELOAD_BIN`.
- GUI: slash commands (`/new`, `/clear`, `/compact`, `/model`, `/profile`, `/export`, `/help`, `/theme`, `/font`), `Ctrl+K` palette, `?`/`F1` help, inspect button copies element JSON, right-click Copy/Revert, `y`/`n` approvals.

## Config, state, redaction

Config `${ORDUST_CONFIG:-~/.config/ordust/config.json}`: flags > env (`OPENAI_BASE_URL`, `OPENAI_API_KEY`, `ORDUST_MODEL`, `ORDUST_STATE_DIR`, `ORDUST_PERMISSION_MODE`) > JSON > defaults. State: `<state_dir>/state.json` (canonical agents), `sessions/<id>.jsonl` (last valid line wins), `<state_dir>/ordo/logs/` and `<state_dir>/ordo/paused/`. Keep tests off real `~/.config/ordust` and `~/.local/state/ordust`; use `/tmp/ordust-*` scratch. Config/credential files mode 600; never print secrets or leak keys into events/state/export; no real API calls in tests (use `tests/common/mod.rs` fake SSE server).

## Architecture map

`main.rs` dispatch; `bin/ordo.rs` canonical ordo entry; `config.rs`, `types.rs`, `state.rs` core/persistence; `engine.rs` + `engine/{api,http,prompt,compact,approval,workspaces,sessions,targets}.rs` turns, SSE, compaction, permissions; `tools.rs` + `tools/{policy,search}.rs` tools/bash policy; `cli.rs` + `cli/{read,write}.rs`, `control.rs` + `control/engine.rs` CLI/IPC; `profiles.rs` Ordo assets; `metadata.rs` `/models` context; `pricing.rs`, `diff.rs`, `rebuild.rs`, `backtest/`; `gui.rs` + `gui/model/` + `gui/view/` UI; `orchestration/{cli,runtime}.rs` Ordo CLI.

## Prompt preloading

`compose_system_prompt` (`src/engine/prompt.rs`) loads base prompt, `## Tool use policy`, `## Ordo skill`, `## Ordo agents`, `## Skill: ordust`, `## Role profile: <name>`, profile skills, workspace prompt and `<cwd>/AGENTS.md` (16 KB per section). Canonical assets live under `assets/ordo/`; role overrides `cwd/.ordust/agents` > `~/.config/ordust/agents`; `~/.agents` overrides are excluded for Ordo core/skill. Empty state lists `ordust (assets/ordo/skills/ordust/SKILL.md)`.

## Modifying ordust

No comments in `src/` or `tests/`; every `.rs` <=500 lines; shared target `/home/ayman/Projects/ordust/target` (jobs=4). Worktrees run targeted tests only, never `cargo build --release` (overwrites the installed binary; only Angel rebuilds on `master`). Verify UI via `/home/ayman/Projects/ordust/scripts/screenshot.sh <STATE_DIR> <OUT.png> [BIN]` (isolated headless cage, never the live compositor). Gate: `cargo test`, `cargo build --release` (master), no comments, <=500-line files, `AGENTS.md` + `README.md` updated. Test harnesses: `core`, `engine`, `gui`, `features`; scratch `/tmp/ordust-scratch`.

Pointers: `AGENTS.md`, `assets/ordo/AGENTS.md`, `assets/ordo/SKILL.md`, `README.md`, `src/lib.rs`.
