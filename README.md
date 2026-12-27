# ordust

A Rust CLI + GPUI GUI agent harness that talks directly to an OpenAI-compatible streaming chat completions endpoint. All agent turns run in-process threads.

## Quickstart

```bash
cargo build --release
mkdir -p ~/.config/ordust
cat > ~/.config/ordust/config.json <<'JSON'
{
  "base_url": "https://api.openai.com/v1",
  "api_key": "YOUR_API_KEY",
  "model": "gpt-4o-mini",
  "system_prompt_file": null,
  "context_cap": 60000,
  "max_turns": 25,
  "max_retries": 3,
  "retry_base_ms": 250,
  "request_timeout_s": 120,
  "acceptance_timeout_s": 600,
  "headers": {},
  "permission_mode": "yolo",
  "worktree_root": "~/.worktrees",
  "editor_cmd": null,
  "notifications": true,
  "pricing": {}
}
JSON
./target/release/ordust
```

Install into `~/.cargo/bin` with `cargo install --path .` and run `ordust` from anywhere.

`ordust` and `ordust gui` launch the GUI. `ordust run [--name NAME]` runs one headless root turn reading its brief from stdin and prints the answer to stdout (tool lines to stderr). `ordust tree [--state-dir DIR]` prints the agent tree read-only. `-h`/`--help` prints usage without opening a window.

## Configuration

Precedence for every field: CLI flag > environment > `${ORDUST_CONFIG:-~/.config/ordust/config.json}` > built-in default.

- JSON keys: `base_url`, `api_key`, `model`, `system_prompt_file`, `context_cap`, `max_turns`, `max_retries` (3), `retry_base_ms` (250), `request_timeout_s` (120), `acceptance_timeout_s` (600), `state_dir`, `headers` (string -> string sent on every model request; configured headers win on conflict), `credential_file` (~-expanded OAuth credential JSON path, optional), `permission_mode` (`yolo` default, `auto`, `strict`), `worktree_root` (~-expanded root directory for `g` git worktrees, default `~/.worktrees`, created if missing), `editor_cmd` (optional editor command for `o`; defaults to `$EDITOR`, else `zed`, else `code`), `notifications` (bool, default true; sends one `notify-send` desktop notification per transition into `blocked` or `error`, silent when `notify-send` is absent), `pricing` (optional object mapping model name -> `{"input_per_mtok": <f64>, "output_per_mtok": <f64>}`; non-negative JSON numbers, enables estimated cost in the status bar).
- Environment: `OPENAI_BASE_URL`, `OPENAI_API_KEY`, `ORDUST_MODEL`, `ORDUST_STATE_DIR`, `ORDUST_MAX_RETRIES`, `ORDUST_RETRY_BASE_MS`, `ORDUST_REQUEST_TIMEOUT_S`, `ORDUST_ACCEPTANCE_TIMEOUT_S`, `ORDUST_PERMISSION_MODE`.
- CLI flags: `--state-dir`, `--model`, `--system-prompt-file`, `--context-cap`, `--max-turns`, `--max-retries`, `--retry-base-ms`, `--request-timeout-s`, `--acceptance-timeout-s`, `--permission-mode`.
- Permission modes (`--permission-mode`, `ORDUST_PERMISSION_MODE`, or `permission_mode` in config; any other value exits with a clear error): `yolo` allows everything; `auto` allows `read`/`grep`/`glob`/`write`/`edit` when the target path resolves inside the agent's cwd (write fence = agent cwd) and requires approval for `bash`, `spawn_agent`, and out-of-cwd writes/edits; `strict` allows only `read`/`grep`/`glob` and requires approval for everything else. Headless `ordust run` denies any approval-needing call with `approval required (permission_mode=<mode>) and no interactive user` and continues the turn.
- Missing key or model errors name both the env var and the config file path; bad JSON or non-positive integer keys exit nonzero.
- `credential_file`: when set, `api_key` is derived from the credential's `access` (any explicit `api_key` is ignored), `x-org-id` is synthesized from `orgID` and `x-opencode-session` defaults to `ordust` when absent from `headers`. The file must exist and contain `type: "oauth"`, `server`, `access`, `refresh` and numeric `expires`, validated before the GUI window or headless run starts. At runtime, shared by GUI and `ordust run`, tokens refresh automatically when `expires <= now + 60s` or on a single HTTP 401 by POSTing `grant_type=refresh_token` to `{server}/auth/device/token`; the credential file is rewritten atomically preserving its other fields (updating `orgID` if `org_id` is returned). A failed refresh (`invalid_grant`) reports `npx @opencode/console login` and never loops.

State lives in `state.json` and session snapshots in `sessions/<agent_id>.jsonl` under `state_dir` (default `~/.local/state/ordust`).

## GUI controls

- Sidebar: 300 px "Workspaces" list with a `+` button, collapsible workspace rows (status dot, compact path, agent count, `error` badge), a blank gap row between workspace groups, and herdr-agent-tree-style two-line agent rows. Roots (`parent_id` None) sit at depth 0 with descendants depth-first pre-order; siblings rank by status (error/blocked, working, done, idle, unknown), role prefix (`foreman`, `planner`, `worker`, `reviewer`, `scout`, other), case-insensitive label, then created. Title lines show a rotating working spinner (`●◐◓◑◒`) or `○` idle, `✓` done, `✗` error, `?` blocked (amber) or `◌` unknown with `│` rails and `├─`/`└─` connectors; the spinner timer only redraws while an agent is working. Detail lines show ancestor/own/children rails plus the worktree (`~` for `$HOME`, otherwise cwd basename) and ` · <git branch>` when in a git repo. Queued and `error`/`needs you` badges append to the title; labels and worktree text cap at 80 codepoints.
- Mouse: click the arrow to collapse/expand a workspace, click a workspace row to select its first agent, click an agent row to select it, click `+` to open the native folder picker (`rfd`, off the UI thread; the picked folder creates a workspace + root agent and selects it), click the input to type, wheel over the transcript to scroll, drag in the transcript to select whole lines (reverse-drag supported), click elsewhere to clear the selection. Selected lines are highlighted. Auto-follow sticks to the newest output until you scroll up; scrolling back to the bottom re-engages it.
- Keys: `Tab` toggle sidebar/input focus, `Left`/`Right` collapse/expand, `Up`/`Down` or `j`/`k` move, `PgUp`/`PgDn` scroll, `Ctrl+C` copy selected transcript lines (or the last assistant message when nothing is selected) to the system clipboard, `Ctrl+F` (or `/` when input unfocused) open transcript search (case-insensitive substring, `Enter`/`n` next, `Shift+Enter`/`p` previous, wrap around, `Esc` closes and restores; match count/current index shown), `h` open the session history overlay for the selected agent (`Up`/`Down` or `j`/`k` select, `Enter` loads, `Esc` closes), `Ctrl+N` (sidebar focused) archive the current session and start a fresh one, `r` rename the selected agent (typed input prefilled with current name, `Enter` saves, `Esc` cancels), `e` export the selected agent's transcript to `<state_dir>/exports/<agent-name>-<timestamp>.md` and show the path in a notice, `w` new workspace (type a path, default cwd), `m` on a workspace row rename workspace (typed input prefilled with the workspace name, `Enter` persists to `state.json`, `Esc` cancels), `X` on a workspace row confirm `Remove workspace <name>? y/n` (`y` cancels its agents' turns and removes the workspace and all its agents from state, `n`/`Esc` cancels), `g` git worktree workspace (type `<repo-path> <branch>`, runs `git -C <repo> worktree add -b <branch> <worktree_root>/<branch>`, creates workspace + root agent on success, shows an error notice with no state change on failure), `o` on a workspace row open it in the editor (`editor_cmd` > `$EDITOR` > `zed` > `code`, detached; failure shows an error notice), `s` set/clear the selected workspace's system prompt (typed input, empty clears, persisted in `state.json`), `A` set/clear the selected workspace's acceptance command, `v` verify the selected workspace (cached), `l` land the selected workspace (fresh verify + commit), `c` compact the selected idle/done agent's history, `x` remove the selected agent and its descendants directly (focus moves to a sibling/parent/workspace), `y`/`n` (or `y`/`n` + `Enter`) approve or deny a pending tool call, `Enter` submit or confirm (or reply to a blocked agent), `Esc` cancels input/search/history when active and otherwise cancels the selected agent's running turn, `q` (sidebar focused) or `Ctrl-D` quit; closing the window quits.
- Cancel / remove: while an agent is working or blocked, a `■ Stop` button in the content header (or `Esc` with sidebar focus) cancels its turn. Cancellation sets the agent to `idle`, shows `cancelled by user` in the transcript, kills any running `bash` process group, releases a blocked `ask_user` wait, and leaves queued prompts queued. Removing an agent cancels its running turn and descendants first, then deletes them from `state.json`.
- Startup selects the first workspace's first agent and restores its transcript (including tool lines) from its session JSONL.
- Verify / land (sidebar focus): workspace rows show a verify badge (`—` none, `⟳` running amber, `✓` passed green or `✓ cached`, `✗` failed red). `A` opens a typed acceptance command input (prefilled with the current command, empty clears, `Esc` cancels); `v` runs `verify_workspace` with the safe cache; `l` opens a typed commit message input (prefilled `ordust: land <date>`, `Esc` cancels) then runs `land_workspace`, which ALWAYS reruns acceptance ignoring cache and commits with `git add -A` + `git commit -m <message>` on pass (clear notices when acceptance fails, nothing to commit, or not a git repo). Results appear in the status bar and as transcript notices. The verify result `{cmd, exit, status, head, ts, output_tail, cached}` is persisted on `Workspace.verify` in `state.json`; the cache lives in `<state_dir>/verify-cache.json`, keyed by workspace id, and hits only when the git tree is clean, HEAD, path and exact command match the last passing result. `acceptance_timeout_s` (default 600) bounds `bash -lc <cmd>` in the workspace cwd and kills its process group on timeout.
- Bottom status bar (single line): `model | <spinner> status | ctx <tokens>/<cap> [███░░░░░░░] | ↑<prompt> ↓<completion> | <n> queued | <compact cwd>` plus `$<cost>` when `pricing` covers the model and a short `needs you:` question hint when blocked. `ctx` is the calibrated chars/4 estimate of the selected agent's current history (10-cell bar, amber at >=75%, red at >=90%); `↑`/`↓` are cumulative prompt/completion tokens recorded on the agent, and cost is `(prompt * input_per_mtok + completion * output_per_mtok) / 1_000_000` formatted to 4 decimals. The transcript renders only the visible line window plus small overscan (spacer elements preserve scroll height), so long sessions stay cheap.

## Agent loop pillars

- Tools: `bash`, `read`, `write`, `edit`, `grep`, `glob`, `spawn_agent` (child limits `MAX_CHILDREN` = 5, `MAX_DEPTH` = 3), `ask_user` (question string). All tool calls in one assistant message execute in order; tool errors are returned to the model so the loop can recover. `grep` and `glob` are literal/bounded (file:line output, ~200 matches / 1 MiB / binary skip).
- System prompt composition (recomputed at every turn start, also in `ordust run`): base system prompt (`--system-prompt-file` / config) -> role profile (`<agent name>` prefix before `-` in `angel`/`foreman`/`planner`/`worker`/`reviewer`/`scout`, read from `<cwd>/.ordust/agents/<role>.md` or `~/.config/ordust/agents/<role>.md`, capped 16 KB) -> workspace system prompt (`Workspace.system_prompt` in `state.json`) -> `<cwd>/AGENTS.md` under `## Project AGENTS.md` (capped 16 KB). Missing files are skipped.
- Context compaction before every request (and manually via `Engine::compact(id)` or GUI `c` on an idle/done agent): system prompt first, one summary message, kept recent turns; atomic assistant/tool_call/tool_result groups are never split; compacted history is persisted to the session JSONL and a visible `compacted <N> messages -> summary` notice is emitted to the transcript.
- Retries: exponential backoff on 429/5xx/transport errors plus request timeout; non-streaming summary calls share the same reliability path; OAuth credentials refresh before expiry and once on HTTP 401 with atomic file update.
- Blocked / `ask_user`: in the GUI, `ask_user` sets the agent to `blocked` with its `pending_question`, shows a `needs you` badge, question banner, input placeholder and status-bar hint, and pauses that agent's turn until you type a reply (delivered as the tool result, status returns to `working`). Headless `ordust run` prints the question to stderr and returns `error: no interactive user (headless)`.
- Approvals: when a tool call needs approval in the GUI, the agent becomes `blocked` with `pending_approval` persisted on `Agent`, the transcript shows `Approve <tool> <args summary>? y/n`, the sidebar shows a `needs you` + `approval` badge, and the status bar shows `approval pending`. `y`/`n` (or `Engine::approve(id, bool)`) resumes the turn with the tool executed or `denied by user`; input submit does not start a new prompt while approval is pending; cancel releases the wait as denied. On startup, stale `pending_approval` is cleared and orphan tool calls get synthetic interrupted results.
- Cancel: per-agent cancel tokens are checked between SSE chunks, retries, tools and turns; synthetic `cancelled` tool results close pending tool calls so session snapshots never contain orphaned tool calls. `bash` runs in its own Unix process group so timeout or cancel kills children too.
- Resume: session JSONL snapshots resume across processes with tool pairs intact; `Engine::new_session` archives the current `<id>.jsonl` as `<id>-1.jsonl`, `<id>-2.jsonl`, … and starts a fresh empty history, `Engine::list_sessions` reports message counts and first user-line previews for current + archived files, and `Engine::use_session` switches the agent's active `session_file` (transcript reloads from it). Stale `working` and `blocked` statuses are reset to `idle` on run/GUI start, clearing `pending_question`/`pending_approval` and repairing orphan tool calls.
- Usage and calibration: provider `usage` when sent, else calibrated chars/4 estimate, accumulated per agent. When `usage.prompt_tokens` is reported, `Agent.token_ratio` updates to `prompt_tokens / estimate` clamped to `0.5..2.0` and is applied to compaction decisions and the status-bar `ctx` display.

## Development

`cargo test` and `cargo build --release` (or `scripts/smoke.sh` for a quick release build + `--help` + read-only `tree` check). Dependencies include `rfd` (native folder picker; default `xdg-portal` + `wayland` features on Linux). Tests use local fake SSE servers and `/tmp/ordust-scratch`; they never write the real config or state dirs.
