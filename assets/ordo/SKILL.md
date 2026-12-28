---
name: ordo-orchestration
description: "Ordo core procedure for every role. Use on ordo tasks."
---

# Ordo

_Budget: 6 KB. Trim before adding._

## Shared role rules
**Loaded.** Skills/profiles ship with the role; trust them.

1. **Shell reads.** Prefix reads with `rtk` (inside ssh too); `rtk bypass <cmd>` for proof; `read` ranges only; `git status` before settle.
2. **Silent.** Only calls, report, `<name>.progress.md`, <=3-line final; prompt+wait = block signal.
3. **Report once** at close to brief path; `orq dispatch` injects header/caps.
4. **Reads.** Brief first; code beats brief; range-first; no edits from compressed views; skip deps/lockfiles.
5. **Facts** `measured@<hash>`/`recalled`; measure recalled facts; summaries never proof.
6. **Guards.** `tools:`/`writes:` are guardrails, not sandbox; no `writes:` = unrestricted (worker: owned + report); shell write outside report path = finding.
7. **Spawn** only roles on your `subagents:` line, in your family (`<role>-<slug>[-<task>]`); `spawn` refuses the rest; Angel any role.
8. **Verbatim.** Pass user words verbatim down every hop to the smallest child; trim only if large, never rewrite.
9. **Scouts.** Planner/foreman/reviewer use read-only scouts; brief covering rest allows 1-2 `file:line` reads; workers read only `AGENTS.md`, brief hooks, owned files; never re-verify `measured@` facts.
10. **Status.** `idle` without report is a turn boundary, not completion; idle accepts dispatch while child runs.

**Wait rule.** No `sleep`+poll, timers, `herdr agent wait`, `--wait`; dispatch, end turn; workers block long jobs in-turn or hand back command.

**Progress notes.** `.progress.md`: short milestones; no re-read after wake. Reports written once, never rebuilt; missing report on done wake: gap.

`python3 skills/ordo-orchestration/scripts/orq.py <cmd>`; children are herdr panes via `spawn`. See `AGENTS.md`.

## Commands

- `orq dispatch <role> <slug> < brief` (stdin): validate/persist, inline wake (no `Read <brief>` turn); `--strict`/`--no-check`.
- `orq start <role> <slug> [--task T] [--scope JSON] [--acceptance-cmd CMD] [--acceptance-timeout N] [--worktree P] [--strict|--no-check "<why>"] < brief`: validate, record, spawn, dispatch; required on create, optional later (passed fields only).
- `orq report <role> <slug> < report.md` (stdin): validates header/caps, atomic write; identical no-op, else `.prev.md` backup; exit 2 bad input.
- `orq land <slug>`: default `head:` from `out/foreman-<slug>.md`, else `out/worker-<slug>.md`; `--commit` overrides; ALWAYS reruns acceptance in shipping; reloads watcher.
- Compact (same codes): `status --porcelain` sorted tabs `family/name/status/pane/stage/workspace`; `watch --selftest` `FAIL = 0`; `doctor` WARN/FAIL + `N/M ok`; `verify` summary + log; `--full` all.
- Safe verify cache: same tree path, clean tree, same HEAD, exact cmd; dirty/changed cmd/moved HEAD/other path/non-git miss. Git-backed worker commits slice, keeps tree clean, runs `orq verify <family-slug>` once (not raw acceptance twice); cite `tree: worker <path> HEAD <short>` + verify output/log. Non-git/mismatched worktree/no slug: run acceptance directly, no cache claim. Foreman on wake runs `orq verify <slug>` once, cites result; no second raw acceptance. `orq land` always reruns acceptance in shipping.

## Briefs

stdin `lands:`, `seam-owner:` in first 10 lines, then:
1. **Decisions:** build/not, trade-off, green; planning: question, output shape.
2. **Dossier:** `file:line` hooks, measured/recalled facts; refusals: `orq dispatch --help`.
3. **Boundaries:** owned/shared/off-limits; no restarts; scratch dir; live data read-only. Foreman briefs also state measured `file:line` dossier, exact acceptance/objective, known slice context, user words verbatim.
4. **Verifiable check** (worker): one copy-paste `single-line` acceptance/Verifiable check plus red-before-fix (or `--no-check`); Visual: Design; persistent: delta + settled-so-far; else self-contained. Proof: `rtk <cmd>`, compound `rtk bypass bash -c '...'` (rtkguard rewrites bare reads).

## Roles and ownership

`agents/<role>.md` (<4 KB) holds role mechanics; `spawn` builds `-e ... --profile <role>`.
- Family `<role>-<slug>[-<task>]`: new scope = new slug; `<task>` lowercase, no numbers; `-N` legacy read-only. Reuse live thread only; `shipped`/`retired` -> fresh slug; failed/abandoned -> `<slug>v<N>`; `spawn` enforces.
- **Direct-worker / thin foreman:** single-slice part with explicit acceptance/objective -> own slug, `orq start worker ...` in one turn (Angel) or foreman's FIRST turn (no scout/planner/exploration); foreman reports same wake turn via `orq report` after `orq verify <slug>`. Foreman crew (scouts/planner/reviewer/workers) handles missing facts, unsettled decisions, multiple slices, shared files/merge, review or unknown approach; skip only when unnecessary. Cap 10 children (workers+foremen; extras queue).
- Shared files: both briefs name them; parent merges, child returns branch/diff/evidence; busy worker takes no queue (new family).
- Triggers: planner on unsettled decision/scope/order; reviewer on substantive trigger/planned work (not one-class diff firing none).
- Scout: read-only, one question, fixed output; parallel scouts merge into one `measured@<head>` dossier.

## One-turn dispatch and batching

Batch parallel calls per turn: compose ALL child briefs and dispatch ALL in ONE turn via stdin `heredoc` inside `orq start`/`orq dispatch` (no temp brief file): `orq start worker notes ... <<'EOF' ... EOF`. No pre-dispatch recon (loaded): no help/status/doctor/source reads, no polls/waits; watcher wakes. Workers write/edit ALL owned files in one turn, run check once, fix only on failure; visual: render once, adjust if broken. On wake read report in ranges, never pane.

## Visual work

Quote `Design intent` verbatim + effect; contradicting spec fails before code. Render foundation slice, confirm intent; acceptance = screenshot of each changed page vs intent, not tests/greps; no renderer: block to Angel.
