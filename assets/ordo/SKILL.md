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
2. **State.** `state.json` agents are canonical; report once at close to your parent via `ordo agent <actor-ref> message <child-ref>` (or your final response if you are the root).
3. **Reads.** Brief first; code beats brief; range-first; no edits from compressed views; skip deps/lockfiles.
4. **Facts** `measured@<hash>`/`recalled`; measure recalled facts; summaries never proof.
5. **Guards.** `tools:`/`writes:` are guardrails, not sandbox; no `writes:` = unrestricted (worker: owned + report); shell write outside report path = finding.
6. **Spawn** only roles on your `subagents:` line. Public refs are `<name>:<NN>` (`angel:01`, `worker-compact-pi:01`); generation increments per name and is never reused after retire.
7. **Verbatim.** Pass user words verbatim down every hop to the smallest child; trim only if large, never rewrite.
8. **Scouts.** Planner/foreman/reviewer use read-only scouts; brief covering rest allows 1-2 `file:line` reads; workers read only `AGENTS.md`, brief hooks, owned files; never re-verify `measured@` facts.
9. **Status.** `idle` without a report is a turn boundary, not completion; `ordo agent list` shows refs, status, profile, parent and cwd.

**Wait rule.** No `sleep`+poll, timers, `--wait`; dispatch, end turn, then read `ordo agent list` or the child's transcript/log. Workers block long jobs in-turn.

**Progress notes.** `.progress.md`: short milestones; no re-read after wake. Reports written once, never rebuilt; missing report on done wake: gap.

`ordo --help` lists the CLI (`ordust ordo ...` is equivalent). Detached one-shot agents run `ordust run --name <name> --profile <profile> --agent-id <id> --state-dir <dir>` with the message on stdin; `ORDUST_ORDO_AGENT_BIN` overrides the spawned binary.

## Commands

- `ordo agent <actor-ref> spawn <name> <profile> [--cwd PATH]`: creates an idle child attached to actor in the tree; validates profile and parent `subagents:` allowlist.
- `ordo agent <actor-ref> message <target-ref> [text]` (stdin if omitted or `-`): starts/reuses the target's existing session when idle/done/error; queues FIFO when busy/paused; actor must be target or ancestor.
- `ordo agent <actor-ref> pause|resume <target-ref>`: `pause` sets a persistent cooperative stop before queued or new work; `resume` clears it and drains the queue.
- `ordo agent <actor-ref> retire <target-ref> [--recursive]`: verified stop (SIGTERM only when cmdline matches this agent's `--agent-id` and state dir), removes from active tree/state, keeps session JSONL and logs; refuses descendants without `--recursive`.
- `ordo agent list [--json]`: lists refs/status/profile/parent/cwd.

`--state-dir DIR` works before or after the command; default `ORDUST_STATE_DIR`. Canonical state: `<state_dir>/state.json`; minimal runtime metadata: `<state_dir>/ordo/logs/` and `<state_dir>/ordo/paused/`. No registry, brief files, reports, verify cache or land commands.

## Working with subagents

Give each child a concrete slice and acceptance in the `message` (verbatim user words + `file:line` hooks + boundaries + one check). Spawn first to attach it to the tree, then message it; busy messages queue in order. Pause holds a child before its next step; resume drains queued messages. Retire stale or finished children when their work is no longer needed. Actors may only command themselves and descendants.

## Roles and ownership

`agents/<role>.md` (<4 KB) holds role mechanics. Enforce the parent profile's `subagents:` allowlist; Angel may command any role. Cap 10 children.
- **Direct-worker / thin foreman:** single slice with explicit acceptance -> own child ref; spawn and message ONE worker in your FIRST turn (no recon); report once at close. Crew handles missing facts, unsettled decisions, multiple slices, shared files/merge, review.
- Shared files: name them in both messages; parent merges, child returns branch/diff/evidence.
- Triggers: planner on unsettled decision/scope/order; reviewer on substantive trigger/planned work.

## Visual work

Quote `Design intent` verbatim + effect; contradicting spec fails before code. Render foundation slice, confirm intent; acceptance = screenshot of each changed page vs intent, not tests/greps.
