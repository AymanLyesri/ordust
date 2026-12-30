# AGENTS.md

Ordo is a role-based orchestration layer implemented in Rust inside `ordust`: markdown role profiles, the `ordo agent` CLI (`ordust ordo agent ...`), and headless `ordust run` agents.

## Layout

- `assets/ordo/SKILL.md` - shared role rules and orchestration procedure (6 KB).
- `assets/ordo/AGENTS.md` - this file: layout, conventions and pointers.
- `assets/ordo/agents/` - role profiles, one `.md` per role (<4 KB).
- `assets/ordo/skills/ordust/SKILL.md` - universal ordust skill (<=4 KB), loaded for every profile.
- `assets/ordo/skills/ponytail/SKILL.md` - ponytail skill.
- `src/orchestration/` - Rust implementation: `cli.rs` (grammar/output), `runtime.rs` (spawn, message, queue, pause, resume, retire, pid identity).
- `src/bin/ordo.rs` - canonical `ordo` binary entry; `ordust ordo ...` stays equivalent.
- `<state_dir>/state.json` - canonical agent tree (`Agent.generation`, `Agent.pid`, `Agent.queue`, `State.generations`).
- `<state_dir>/ordo/logs/` - detached run logs; `<state_dir>/ordo/paused/` - cooperative pause flags.

Profiles and skills are bundled in the `ordust` repo under `assets/ordo/` and preloaded verbatim into the system prompt with their source paths; edit them in-repo. `compose_system_prompt` always includes `## Skill: ordust` between `## Ordo agents` and `## Role profile: <name>`; empty state and `/profile` list `ordust (assets/ordo/skills/ordust/SKILL.md)` in Skills. Local role profile overrides: `<cwd>/.ordust/agents/<role>.md` > `~/.config/ordust/agents/<role>.md` > bundled. Other skills may be overridden at `~/.agents/skills/<skill>/SKILL.md`. The legacy external Ordo skill directory under `~/.agents` and `~/.agents` overrides of the universal `ordust` skill are excluded from resolution.

## Commands

Run from the repo root; `ordo --help` lists all commands and flags.

- `ordo agent <actor-ref> spawn <name> <profile> [--cwd PATH]`: create an idle child attached to actor; role/profile validated against parent `subagents:`.
- `ordo agent <actor-ref> message <target-ref> [text]`: stdin when text is omitted or `-`; starts/reuses the exact existing agent session on idle/done/error, queues FIFO on busy/paused; actor must be target or ancestor.
- `ordo agent <actor-ref> pause|resume <target-ref>`: persistent cooperative pause and FIFO queue resume; status `paused` is non-active in the GUI tree.
- `ordo agent <actor-ref> retire <target-ref> [--recursive]`: verified stop (SIGTERM only when `/proc/<pid>/cmdline` matches `run --agent-id <id> --state-dir <dir>`), removes active tree/state records, keeps session JSONL and logs; refuses descendants without `--recursive`.
- `ordo agent list [--json]`: refs, status, profile, parent ref, cwd, queue length.
- Global `--state-dir DIR` before or after the command; `ORDUST_STATE_DIR` sets the default, `ORDUST_ORDO_AGENT_BIN` overrides the spawned binary.
- Detached runs are `ordust run --name <name> --profile <profile> --agent-id <id> --state-dir <dir>` with the message on stdin; output appends to `<state_dir>/ordo/logs/<name>-<NN>.log` (`worker:01` -> `worker-01.log`).

## Conventions

- Public refs are `<name>:<NN>` (`angel:01`, `worker-compact-pi:01`); `State.generations` increments per name and never reuses a generation after retire; internal `Agent.id` and `session_file` are preserved.
- `assets/ordo/agents/*.md` single-source role mechanics and `subagents:` allowlists; keep each under 4 KB. Roles: angel, foreman, planner, researcher, reviewer, scout, worker.
- `assets/ordo/SKILL.md` single-source shared role rules and command contracts; keep under 6 KB.
- Prefix shell reads with `rtk`; `rtk bypass <cmd>` for proof (hashes, tests, exit codes) - summaries are not proof; compound proof uses `rtk bypass bash -c '...'`.
- One-turn batching: compose ALL child messages and spawn/message them in ONE turn; batch parallel writes/edits + one acceptance check per turn; no pre-dispatch recon.
- Direct-worker / thin foreman: single-slice part with explicit acceptance gets its own child ref via `ordo agent <actor> spawn` + `message` in the first turn (no scout/planner/exploration); commit slice, keep tree clean, report once at close. Foreman uses scouts/planner/reviewer/workers for missing facts, decisions, slices, shared files or review. Dossier-rich foreman messages carry `file:line` facts, boundaries, exact acceptance, user words verbatim.
- Green state is qualitative (red-before-fix then green acceptance, full test/build gate), not a hardcoded changing count.

## Pointers

- `SKILL.md` - full procedure: shared role rules and orchestrator half.
- `skills/ordust/SKILL.md` - universal ordust harness reference.
- `README.md` - quickstart, configuration and feature reference.
