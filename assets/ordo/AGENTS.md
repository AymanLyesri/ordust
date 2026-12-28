# AGENTS.md

Ordo is a role-based orchestration layer for Pi-Bolt coding agents under Herdr: markdown role profiles, a Python CLI and five Pi extensions.

## Layout

- `agents/` - role profiles, one `.md` per role.
- `benchmarks/` - task (`page.md`: four independent websites `notes/`, `ledger/`, `atlas/`, `pulse/`) and findings (`benchmarks/findings.md`).
- `extensions/` - Pi extensions: every `extensions/*.ts` is shipped; `extensions/profile.ts` injects the profile and sibling `SKILL.md` into the system prompt (`before_agent_start`), so agents launch with `--no-skills` and no `--skill` and must not re-read SKILL/profiles/source.
- `scripts/` - `orq.py` shim plus `orq_impl/` (stdlib only, nothing to install).
- `tests/` - `bun:test` TypeScript tests for the extensions.

## Commands

Repo root; Python stdlib only, `bun` for tests.

- `python3 scripts/orq.py ...` - CLI (`--help` lists all commands). `start`/`dispatch`/`report` take stdin briefs/reports via one-turn `heredoc` inside the bash call (no temp brief file); see `SKILL.md` for inline wakes, thin foreman/direct-worker routing and safe verify cache. `spawn` remains the low-level pane creator.
- `bun test tests` - green gate (exit 0).
- `python3 scripts/orq.py watch --selftest` - watcher self-check, no model: exit 0, `FAIL = 0`, `PASS` floor; `--full` lists all checks.
- `python3 scripts/orq.py doctor` - env/profile/pi-bolt check; run before blaming an agent; exit 0; `--full` lists OK checks too.
- `python3 scripts/orq.py verify <slug>` - reruns acceptance unless the safe cache hits (same tree path, clean tree, same HEAD, exact cmd); worker may verify its own family, foreman reuses; `--full` prints full output. `orq land <slug>` always reruns acceptance in shipping and reloads the watcher.
- `python3 scripts/orq.py status --porcelain` - one tab-separated line per agent (sorted, no headers/warnings).
- `python3 scripts/orq.py benchmark benchmarks/page.md` - 4 independent tasks; browser/screenshot-free objective (files only: no external URLs, local CSS/JS refs, no inline style/script, svg/footer, @media, `node --check`); per-model and per-agent/per-session tokens, cost, cache hit, wall, turns; see `benchmarks/findings.md`.
- `python3 scripts/orq.py prune` - sweep dead sessions and stale pane ids; `orq extensions --link` - link shipped extensions for plain pi-bolt.

## Conventions

- `agents/*.md` single-source model, subagents, persistent, tools, writes, skills: change pins there, not in code/docs; keep each under 4 KB.
- `SKILL.md` single-source shared role rules and command contracts; keep under 6 KB. Its "Shell reads" rule 1 block is hash-checked by `doctor`: do not reformat it.
- Pi-Bolt (`paths.pi_bolt_bin`) replaces stock pi for ordo launches/checks; `paths.pi_bolt_shim_env` prepends a TMP/bin/pi -> pi-bolt shim via `--env` on pane splits/benchmark workspace so `herdr agent start --kind pi` launches Pi-Bolt. Interactive pi launches add `--herdr-pi`. Protocol names (`--kind pi`, `PiHarness` `"pi"`, `pi-sessions`) stay for herdr compatibility. `doctor` checks pi-bolt PATH/version/`--list-models`; plain benchmark invokes pi-bolt. Ante `write_ante_profile` injects the profile and `SKILL.md` too.
- Extensions load via `-e <SKILL>/extensions/<name>.ts` + `--profile <role>` or `~/.pi/agent/extensions/ordo-*.ts` symlinks (`orq extensions --link`) for plain `pi-bolt` (angel default); `doctor` requires all linked; pi dedupes realpaths, explicit `-e` wins.
- Spawn/fresh/dispatch/reset inherit the caller pane's harness (pi or Ante); Ante hooks live at `~/.ante/hooks.json` -> `~/.ante/hooks/ordo-herdr.py`. `watch --selftest` stubs `role_models`/`pi_model_refs`; `doctor` checks pins against pi-bolt and Ante catalogs.
- Runtime root: spawned agents load from `~/.agents/skills/ordo-orchestration` (`ORQ_AGENTS_DIR`/`ORQ_SKILLS_DIR` override); tree code stays root for tests, doctor, land.
- Dispatch to a working agent queues the brief on its registry entry (exit 5); watcher delivers FIFO on idle (idle path exits 0/3).
- Prefix shell reads with `rtk`; `rtk bypass <cmd>` for proof (hashes, tests, exit codes) - summaries are not proof; compound proof uses `rtk bypass bash -c '...'`.
- One-turn batching: compose ALL child briefs and dispatch them in ONE turn via stdin heredoc; batch parallel writes/edits + one acceptance check per turn; end turn after dispatch (watcher wakes). No pre-dispatch recon.
- Direct-worker / thin foreman: single-slice part with explicit acceptance/objective gets its own slug via one-turn `orq start worker <slug> ...` heredoc (Angel or foreman's first turn; no scout/planner/exploration). Worker commits slice, keeps tree clean, then `orq verify <family-slug>` once; foreman reports same wake turn via `orq report` after `orq verify <slug>`. Foreman uses scouts/planner/reviewer/workers for missing facts, decisions, slices, shared files or review. Dossier-rich foreman briefs carry `file:line` facts, boundaries, exact acceptance, user words verbatim.
- `orq land <slug>` default commit `head:` from `out/foreman-<slug>.md`, fallback `out/worker-<slug>.md` (foreman wins); `--commit` overrides; acceptance always reruns in shipping.
- Green state is qualitative (red-before-fix then green acceptance, `bun test tests`, `watch --selftest` with `FAIL = 0`), not a hardcoded changing count.

## Pointers

- `SKILL.md` - full procedure: shared role rules and orchestrator half.
- `README.md` - quickstart, diagram, benchmark results, STT install.
