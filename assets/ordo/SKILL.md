---
name: ordo-orchestration
description: "Ordo core procedure for every role. Use on ordo tasks."
---

# Ordo

_Budget: 6 KB. Trim before adding._

## Where it lives

Ordo core, profiles and skills are bundled in the `ordust` repo under `assets/ordo/` (`SKILL.md`, `AGENTS.md`, `agents/<role>.md`, `skills/ordust/SKILL.md`, `skills/ponytail/SKILL.md`) and preloaded verbatim into the system prompt with source paths. `skills/ordust/SKILL.md` is the universal ordust skill loaded for every profile. Edit them in-repo. Role overrides: `<cwd>/.ordust/agents/<role>.md` > `~/.config/ordust/agents/<role>.md` > bundled; other skills may be overridden at `~/.agents/skills/<skill>/SKILL.md`. The legacy external Ordo skill directory under `~/.agents` is excluded, as is a `~/.agents` override of the universal `ordust` skill.

## Shared role rules
**Loaded.** Skills/profiles ship with the role; trust them.

1. **Shell reads.** Prefix reads with `rtk` (inside ssh too); `rtk bypass <cmd>` for proof; `read` ranges only; `git status` before settle.
2. **Silent.** Only calls, report, `<name>.progress.md`, <=3-line final; blocked = his call.
3. **Report once** at close via `ordust ordo report <role> <slug>`; validate/persist there.
4. **Reads.** Brief first; code beats brief; range-first; no edits from compressed views; skip deps/lockfiles.
5. **Facts** `measured@<hash>`/`recalled`; measure recalled facts; summaries never proof.
6. **Guards.** `tools:`/`writes:` are guardrails, not sandbox; no `writes:` = unrestricted (worker: owned + report); shell write outside report path = finding.
7. **Spawn** only roles on your `subagents:` line in your family (`<role>-<slug>[-<task>]`); Angel any role. Detached `ordust run` spawns carry the brief on stdin.
8. **Verbatim.** Pass user words verbatim down every hop to the smallest child; trim only if large, never rewrite.
9. **Scouts.** Planner/foreman/reviewer use read-only scouts; brief covering rest allows 1-2 `file:line` reads; workers read only `AGENTS.md`, brief hooks, owned files; never re-verify `measured@` facts.
10. **Status.** `idle` without report is a turn boundary, not completion; `ordust ordo status` shows registry state and promotes queued briefs.

**Wait rule.** No `sleep`+poll, timers, `--wait`; dispatch, end turn, then read `status` / `out/<family>.md` / `logs/<family>.log`. Workers block long jobs in-turn.

**Progress notes.** `.progress.md`: short milestones; no re-read after wake. Reports written once, never rebuilt; missing report on done wake: gap.

`ordust ordo --help` lists the CLI. Detached agents run `ordust run --name <role>-<slug> --profile <role> --state-dir <dir>` with the brief on stdin; `ORDUST_ORDO_AGENT_BIN` overrides the spawned binary.

## Commands

- `ordust ordo status [--json]`: promote queued briefs for idle records; print registry (`family/name/status/-/stage/worktree`) or JSON.
- `ordust ordo start <role> <slug> [--task TEXT] [--scope JSON] [--acceptance-cmd CMD] [--acceptance-timeout N] [--worktree PATH] < brief`: validate role, slug (`^[a-z0-9][a-z0-9-]*$`) and brief, record and spawn detached agent in its worktree; refuses when family is busy.
- `ordust ordo dispatch <role> <slug> < brief`: spawn when idle; when busy, queue the brief under `pending/` for promotion on idle.
- `ordust ordo report <role> <slug> < report.md` (stdin): validate canonical header (status/summary/head/tree/worktree/blocker/evidence/log; status <=80, others <=240), rotate `.prev.md` only on content change, update status/stage, promote pending briefs.
- `ordust ordo verify <slug> [--timeout N]`: run acceptance (`bash -lc` in the worktree, own process group, output/log under `logs/verify-<slug>.log`); safe cache hits iff same worktree path, clean git tree, same HEAD and exact command.
- `ordust ordo land <slug> [--commit MSG]`: refuse busy/dirty/non-git, fresh verify bypassing cache, then `git add -A` + `git commit -m <message>`; default message from `head:` in `out/foreman-<slug>.md`, else `out/worker-<slug>.md`.
- `ordust ordo retire <slug>`: SIGTERM only for the recorded pid whose `/proc/<pid>/cmdline` exactly matches `run --name <family> --profile <role>`, mark `retired`.

`--state-dir DIR` works before or after the subcommand; default `ORDUST_STATE_DIR`. State: `<state_dir>/ordo/` (`registry.json`, `briefs/`, `out/`, `logs/`, `pending/`, `verify-cache.json`). Git-backed workers commit and keep the tree clean for the verify cache; `land` always reruns acceptance.

## Briefs

stdin `lands:`, `seam-owner:` in first 10 lines, then:
1. **Decisions:** build/not, trade-off, green; planning: question, output shape.
2. **Dossier:** `file:line` hooks, measured/recalled facts.
3. **Boundaries:** owned/shared/off-limits; no restarts; scratch dir; live data read-only.
4. **Verifiable check** (worker, required fenced `## Verifiable check` block): one copy-paste single-line acceptance plus red-before-fix; Visual: Design; else self-contained. Proof: `rtk <cmd>`, compound `rtk bypass bash -c '...'`.

## Roles and ownership

`agents/<role>.md` (<4 KB) holds role mechanics. `ordust ordo start|dispatch` builds `ordust run --name <family> --profile <role> --state-dir <dir>`.
- Family `<role>-<slug>[-<task>]`: new scope = new slug; `<task>` lowercase, no numbers; reuse live record only when idle/done; `shipped`/`retired` -> fresh slug; failed/abandoned -> `<slug>v<N>`.
- **Direct-worker / thin foreman:** single-slice with acceptance -> own slug; dispatch ONE worker in your FIRST turn (no recon); report via `ordust ordo report` after `verify`. Crew handles missing facts, unsettled decisions, multiple slices, shared files/merge, review. Cap 10 children.
- Shared files: both briefs name them; parent merges, child returns branch/diff/evidence.
- Triggers: planner on unsettled decision/scope/order; reviewer on substantive trigger/planned work.

## One-turn dispatch and batching

Compose ALL child briefs and dispatch them in ONE turn via stdin `heredoc` inside `ordust ordo start`/`dispatch` (no temp brief file): `ordust ordo start worker notes ... <<'EOF' ... EOF`. No pre-dispatch recon; batch parallel writes/edits + one acceptance check per turn; end turn after dispatch.

## Visual work

Quote `Design intent` verbatim + effect; contradicting spec fails before code. Render foundation slice, confirm intent; acceptance = screenshot of each changed page vs intent, not tests/greps.
