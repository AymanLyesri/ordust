# AGENTS.md

Ordo is a role-based orchestration layer implemented in Rust inside `ordust`: markdown role profiles, the `ordust ordo` CLI, and headless `ordust run` agents.

## Layout

- `assets/ordo/SKILL.md` - shared role rules and orchestration procedure (6 KB).
- `assets/ordo/AGENTS.md` - this file: layout, conventions and pointers.
- `assets/ordo/agents/` - role profiles, one `.md` per role (<4 KB).
- `assets/ordo/skills/ordust/SKILL.md` - universal ordust skill (<=4 KB), loaded for every profile.
- `assets/ordo/skills/ponytail/SKILL.md` - ponytail skill.
- `src/orchestration/` - Rust implementation: `cli.rs`, `registry.rs`, `brief.rs`, `spawn.rs`, `report.rs`, `verify.rs`, `land.rs`, `paths.rs`.
- `<state_dir>/ordo/` - runtime state: `registry.json`, `briefs/`, `out/`, `logs/`, `pending/`, `verify-cache.json`.

Profiles and skills are bundled in the `ordust` repo under `assets/ordo/` and preloaded verbatim into the system prompt with their source paths; edit them in-repo. `compose_system_prompt` always includes `## Skill: ordust` between `## Ordo agents` and `## Role profile: <name>`; empty state and `/profile` list `ordust (assets/ordo/skills/ordust/SKILL.md)` in Skills. Local role profile overrides: `<cwd>/.ordust/agents/<role>.md` > `~/.config/ordust/agents/<role>.md` > bundled. Other skills may be overridden at `~/.agents/skills/<skill>/SKILL.md`. The legacy external Ordo skill directory under `~/.agents` and `~/.agents` overrides of the universal `ordust` skill are excluded from resolution.

## Commands

Run from the repo root; `ordust ordo --help` lists all commands and flags.

- `ordust ordo start <role> <slug> [--task TEXT] [--scope JSON] [--acceptance-cmd CMD] [--acceptance-timeout N] [--worktree PATH] < brief`: validate, record, spawn detached agent. `start`/`dispatch`/`report` take stdin via one-turn `heredoc` inside the bash call (no temp brief file).
- `ordust ordo dispatch <role> <slug> < brief`: spawn when idle; queue under `pending/` when busy, promoted on idle by `status`/`report`.
- `ordust ordo status [--json]`: promote pending briefs, then print registry (`family/name/status/-/stage/worktree`) or JSON.
- `ordust ordo report <role> <slug> < report.md` (stdin): validate canonical header, rotate `.prev.md` only on content change, update status/stage and promote pending briefs.
- `ordust ordo verify <slug> [--timeout N]`: rerun acceptance unless the safe cache hits (same worktree path, clean tree, same HEAD, exact cmd); logs under `logs/verify-<slug>.log`. `land` always reruns acceptance.
- `ordust ordo land <slug> [--commit MSG]`: refuse busy/dirty/non-git, fresh verify, `git add -A` + `git commit -m`; default message from `head:` in `out/foreman-<slug>.md`, else `out/worker-<slug>.md`; `--commit` overrides.
- `ordust ordo retire <slug>`: SIGTERM only for the recorded pid whose `/proc/<pid>/cmdline` exactly matches `run --name <family> --profile <role>`; mark `retired`.
- Global `--state-dir DIR` before or after the subcommand; `ORDUST_STATE_DIR` sets the default, `ORDUST_ORDO_AGENT_BIN` overrides the spawned binary.
- Host processes use `ordust run --name <family> --profile <role> --state-dir <dir>` with the brief on stdin; detached output appends to `logs/<family>.log`.

## Conventions

- `assets/ordo/agents/*.md` single-source role mechanics and `subagents:` allowlists; keep each under 4 KB.
- `assets/ordo/SKILL.md` single-source shared role rules and command contracts; keep under 6 KB.
- Registry keys are `<role>-<slug>`; slugs match `^[a-z0-9][a-z0-9-]*$`; roles: angel, foreman, planner, researcher, reviewer, scout, worker. `get_record` accepts `<slug>` or `<role>-<slug>`.
- Briefs start with `lands:` and `seam-owner:` in the first 10 lines. Reports start with canonical ordered header keys `status`, `summary`, `head`, `tree`, `worktree`, `blocker`, `evidence`, `log` (status <=80 chars, others <=240, `log`/`worktree` first path token <=120); exit 2 on violations.
- Verify cache is safe: same tree path, clean git tree, same HEAD, exact cmd, last pass. Git-backed workers commit their slice, keep the tree clean and run `ordust ordo verify <family-slug>` once; cite `tree: worker <path> HEAD <short>` + verify output/log. Non-git or dirty tree misses the cache (correct, slower).
- One-turn batching: compose ALL child briefs and dispatch them in ONE turn via stdin heredoc; batch parallel writes/edits + one acceptance check per turn; no pre-dispatch recon.
- Direct-worker / thin foreman: single-slice part with explicit acceptance/objective gets its own slug via one-turn `ordust ordo start worker <slug> ...` heredoc (Angel or foreman's first turn; no scout/planner/exploration). Worker commits slice, keeps tree clean, then `ordust ordo verify <family-slug>` once; foreman reports same wake turn via `ordust ordo report` after `ordust ordo verify <slug>`. Foreman uses scouts/planner/reviewer/workers for missing facts, decisions, slices, shared files or review. Dossier-rich foreman briefs carry `file:line` facts, boundaries, exact acceptance, user words verbatim.
- Prefix shell reads with `rtk`; `rtk bypass <cmd>` for proof (hashes, tests, exit codes) - summaries are not proof; compound proof uses `rtk bypass bash -c '...'`.
- Green state is qualitative (red-before-fix then green acceptance, full test/build gate), not a hardcoded changing count.

## Pointers

- `SKILL.md` - full procedure: shared role rules and orchestrator half.
- `skills/ordust/SKILL.md` - universal ordust harness reference.
- `README.md` - quickstart, configuration and feature reference.
