# cdamux — architecture (v0 target)

## Principles

1. **tmux is the database** — sessions, panes, and attach semantics stay in tmux.
2. **Daemon = tailnet API server only** — `cdamux list` and the TUI read tmux
   directly (no IPC, no cache); `cdamuxd` is only needed for the tailnet HTTP API.
3. **Clients** — CLI first (`cdamux`, `cdamux --pick`); web on tailnet v0.2; mobile
   via Mosh/SSH to CLI or browser on tailnet (no native app v0).
4. **No telemetry** — default off, no network except explicit tailnet bind.

## Components

```text
┌─────────────────────────────────────────────────────────────┐
│  Terminals: Ghostty, phone (Mosh), browser (tailnet)        │
└────────────┬───────────────────────────────┬────────────────┘
             │                               │
      ┌──────▼──────┐                 ┌──────▼──────┐
      │  cdamux     │                 │  cdamux-web │
      │  (CLI/TUI)  │                 │  (static)   │
      └──────┬──────┘                 └──────┬──────┘
             │                               │ HTTP (tailnet)
             │                        ┌──────▼──────┐
             │                        │  cdamuxd    │
             │                        │  (API only) │
             │                        └──────┬──────┘
      ┌──────▼───────────────────────────────▼──────┐
      │  tmux  default socket or `-L cdamux` (TBD)   │
      └──────────────────────────────────────────────┘
```

## Crates

| Crate | Responsibility |
| ----- | -------------- |
| `cdamux-core` | Config, types, `GroupBy`, discover, session id |
| `cdamuxd` | Tailnet HTTP API server |
| `cdamux-cli` | clap, `list`/`attach`/`spawn`/`doctor`, `--pick` TUI |

## State root (`CDAMUX_HOME`)

Default `${XDG_STATE_HOME:-~/.local/state}/cdamux`. Override with `CDAMUX_HOME`.
Config stays on the XDG config path (`~/.config/cdamux/config.toml`) unless
`CDAMUX_CONFIG` points at a file. Layout (ADR-011):

```text
$CDAMUX_HOME/
├── agents/<agent-id>.json     # Agent entity (a-xxxxx); atomic write
├── agents/<session>.jsonl     # CLI sub-agent ledger (hooks; separate from entities)
├── runs/<run-id>.json         # Run + nodes
├── sessions/<session>.json    # Restore registry (ADR-009)
├── archive/agents|runs|inbox/ # Retention sink (`cdamux state gc`)
├── inbox/<agent-id>.jsonl     # messages received (append-only, ≤ 2 KB/line)
├── inbox/<agent-id>.cursor    # ack byte offset for `msg read --ack`
├── say/<agent-id>.jsonl       # `cdamux say` prompts queued until a turn end (docs/say.md)
├── events.jsonl               # events feed journal (`cdamux events`, docs/events.md)
├── events.1.jsonl             # previous rotated segment
├── measures/<monday>.json     # weekly factory measures kept past log retention (docs/measures.md)
└── board-index.json           # foam-board resume cache (ADR-016); never SoT
```

`board-index.json` is rebuilt from each discovered project's `foam/board` by
`cdamux board refresh` (default: `git fetch` + local files; `--pull` for
`git pull --ff-only`). Read with `cat "$CDAMUX_HOME/board-index.json"` or
`cdamux board`. Beamy names/paths/`beamysoftware/*` remotes are omitted;
missing foam is a skip entry and refresh still exits 0. Read-only: an in-progress or
in-review card whose PR is merged is listed under the project's `drift` and on stderr
with the fix (`cdamux board reconcile --pr`); refresh never commits (ADR-016 §3b).

Writers use `cdamux state set|get|append` and `cdamux msg send|read` (private JSON).
`cdamux state gc` archives then removes `done`/`error` agents and finished runs
(`ok`/`blocked`/`done`/`error`) with no live host whose file mtime is older than
`[state].retention_days` (default 14) in `config.toml`. `--unrestorable` (or
`--retention-days 0`) archives eligible records immediately. Aborts when
tmux sessions cannot be listed — no server, another socket, missing binary (fail
closed: a cron without `TMUX_TMPDIR` must not finalize every agent). Inbox files whose
agent record is gone move to `archive/inbox/` once untouched for the retention period. An archived agent's `inbox/<id>.jsonl` and
`.cursor` move to `archive/inbox/`; an existing archive of the same name is kept and
the new one gets a `.<unix_secs>` suffix. Dormant resumable agents (session restore
registry, ADR-009) are never GC'd. Idle / working / live hosts are never GC'd.
`cdamux orch new` runs the same pass (configured retention) before it spawns (Q18);
otherwise manual. See [restore.md](restore.md).

**One home (#391).** Every pane cdamux spawns gets the spawner's explicit
`CDAMUX_HOME` (`tmux new-session -e` and a prefix on the agent command), so hooks
and the agent never fall back to another tree; `worker spawn` / `orch new` print
`home=<path>`. Without an exported `CDAMUX_HOME` nothing is propagated (the XDG
fallback is what #391 leaves behind): spawn prints `(fallback, not propagated)` and
warns. `cdamux state migrate-home [--apply]` (dry-run by default) renames the
legacy `${XDG_STATE_HOME:-~/.local/state}/cdamux` to `cdamux.archived-<unix_secs>`
(refused while one of its agents still runs) and archives ghost orchestrator records:
a record whose tmux session now runs another agent (`@cdamux_id`), or whose run lives
in the legacy tree. Dormant orchestrators are kept (ADR-009). Needs `CDAMUX_HOME` set.

**Worker build env.** Workers (spawn, restore, `launch`, `cdamux run` agents) run with
`CARGO_INCREMENTAL=0` unless the spawner set a value: the EDR scans every written file and
incremental builds write thousands. Owner shells and orchestrators are untouched.

**Writes.** Every agent write (`state set|append`, finalize, dismiss) is one
read-modify-write under the record's lock (`state_update`); a status change stamps
`status_ts` and emits one events `status` item. `state append --sticky` (hooks) keeps
a sticky `done`/`error`/`blocked` unless the new status is `working`, checked under
the lock, and never creates a missing record. `state set|append` refuse an unknown
agent status (exit 2).

Permanent kill — Fleet `x`, navigator `x` and `cdamux worker kill` share
`kill_permanent` — kills the session, forgets its restore record (so `restore` never
respawns it), finalizes agents with that host and live runs with that
`session` (`status=error`, `ended_at`, clear host) so recreating the same tmux name
cannot re-attach stuck graphs (#307). Graph / Fleet bind for a session uses only
`@cdamux_run` — never a live run whose JSON `session` field merely matches the
tmux name (#335 / ADR-007). `cdamux restart` does **not** finalize (restore needs
the agent).

| Kill / dismiss path | Finalize / archive? | After recreate same name |
| --- | --- | --- |
| Fleet / nav `x`, `worker kill` | yes (`kill_permanent`: finalize + forget restore record) | no live graph/workers under the new session |
| Fleet / nav `d` | yes (shared finalize + archive of finished/orphan run/worker; dormant kept) | row gone from live `$CDAMUX_HOME`; multi-entity asks `d` again |
| `tmux kill-session` (raw) | no (restart must keep state) | no name-only re-attach; orphan stays at project root until sweep |
| `cdamux restart` | no | same host continues; agent state kept |

One-shot cleanup for already-orphaned dogfood state (raw kill leftovers, pre-#307
binaries still on `PATH`):

```bash
# Rebuild / put the current binary first on PATH, then:
cdamux state gc --sweep-orphans --dry-run   # preview
cdamux state gc --sweep-orphans            # finalize dead-host working/running, then retention
```

`--sweep-orphans` skips ADR-009 resumable dormant agents; headless live runs (no
`session`) are left alone.

Test leftovers (#675): `cdamux state purge-fixtures` lists agents and runs whose `cwd` /
`repo` is under `/tmp`, `/private/var/folders`, `$TMPDIR`, `*/fixtures/*` or `*/target/*`
(and agents of such a run), and changes nothing. Records with a live tmux host or session
are never listed. The list ends with a plan id; after the owner reads it,
`cdamux state purge-fixtures --yes --plan <id>` archives them under `$CDAMUX_HOME/archive/`,
and refuses when the set changed since the listing.
State files are written tmp + rename (`<file>.tmp.<pid>.<n>`). New agent ids skip any
id that already has `agents/<id>.json` or `inbox/<id>.jsonl`.
A run publishes run + nodes and one Agent per worker to
cdamux state only (hard cut #252). Repo
`.orch/` keeps work artefacts (locks, worker logs, progress) — not Fleet state.
With `$CDAMUX_AGENT_ID` set the run's `parent` is that agent (sub-run). Spawn
mints `a-xxxxx`, sets `@cdamux_id`, exports `CDAMUX_AGENT_ID`, and records the
product client name (`claude` | `cursor` | `opencode` | `codex` | `antigravity`; aliases like
`agent` / `cursor-agent` / `agy` normalise on write — orch `@cdamux_agent` uses the same
product names). Entity `parent` is the parent's agent id (resolved from the
registry), or `null` when unknown; `@cdamux_parent` stays the tmux session name
for Fleet nesting. Renaming a tmux session updates `host` via
`session_registry::rename` and does not move `agents/<id>.json`.
When orch is a sub-run, it also `cdamux msg send`s to the parent: one message per
worker reaching `done` / `blocked` / `error`, and one at run end with `ref` to
`.orch/integrator-report.md` (at-most-once markers under `.orch/run/`; no-op
without the binary or parent id).

What each client supports (hooks, delivery, worker boundary, spawn / restore, kit
install) and the known gaps: [client-parity.md](client-parity.md).

### Inbox messages (ADR-011 §4)

`cdamux msg send --to <id|host|name> --kind report|ask|elevate|done|error|relay|answer [--ref path] "text"`
(`elevate`: one admin action a human approves, see [elevate.md](elevate.md)) appends one JSON line to `$CDAMUX_HOME/inbox/<to>.jsonl` (`id`, `ts`, `from`, `to`,
`kind`, `text`, optional `ref`). `from` defaults to `$CDAMUX_AGENT_ID`. Target may be
an agent id, tmux host, or worker `name` (slice 2).

Delivery ([ADR-018](../../foam/decisions/ADR-018-message-delivery-wake-line.md)), the
same for workers and orchestrators. A message body is **never typed into a pane**:

- **Mid-turn** (agent field `turn: running`, written by the status hook at prompt submit
  and permission requests): nothing is typed. Claude's `Stop` hook finds the unread
  lines, acks them (`cdamux msg read --ack --max-bytes 8000`: at most ~8 KB per hand-over,
  the rest at the next stop) and blocks the stop with the full bodies as the reason, so
  the turn goes on with them. Output `turn-end`.
- **At rest**: a Claude agent with `turn: ended` (written at a turn-ending `Stop`, or at a
  `SessionStart` from `resume` / `clear`). When `turn` is set, it is trusted for every
  client (Cursor hooks already write it): `running` is never typed into; `ended` is at
  rest except `working` / `needs_input`. A Claude agent with a status but no `turn` yet
  (before its first prompt: startup dialogs) waits. Other clients with no `turn` (or
  Claude without hooks): status `idle` / `done` / `error` / unset and a pane tail that is
  not a prompt. `blocked` without `turn` stays in the inbox until `relay` / `answer`.
  `turn: exited` (session end, the pane may be a shell) never wakes. Once the
  pane has been quiet for
  60 s (`CDAMUX_WAKE_QUIET_SECS`), the fixed line `📨 N messages` is typed with Enter,
  never after `C-u`: a human draft untouched for 60 s gets the line appended and is
  submitted with it, never wiped. A non-empty input line is not detected: Claude Code's
  grey prompt suggestion reads as typed text in a pane capture (#402), so skipping on
  "text after the prompt" would hold the wake back on every idle Claude pane. Claude's `UserPromptSubmit` hook then injects the bodies and acks them. Clients
  that cannot inject (Cursor, codex, opencode, or no turn hooks) get
  `📨 N messages — cdamux msg read --ack`. Output `woken`.
- **At rest, pane not quiet yet**: `msg send` starts a detached `cdamux msg wake <id>`
  (one per agent; it also polls a mid-turn agent as a backstop for a line that missed
  the `Stop` hook, stops when the inbox is read, the pane is gone, or after 6 h). Output
  `scheduled`. **Limit:** the waker is a plain process, not a service. After its 6 h cap
  or a reboot (which also ends the tmux panes) no waker is left: unread lines wait until
  the agent's next prompt or turn end, the next `msg send` to it, or a manual
  `cdamux msg wake <id>` (hidden command). Nothing restarts a waker on its own.
- **No live pane**, or no safe moment (`blocked` without `turn`, `turn: exited`): the
  line waits in the inbox. Output `inbox`. A live host whose plan is Now / After /
  TurnEnd is never reported `inbox` (`done` on a live Cursor pane was this bug, #444).
- **Per-sender bound** (ADR-023 guard 6a, checked before any append or side effect): a
  line that repeats the sender's newest unread line in that inbox (same kind, text and ref),
  or any line once the sender holds `[orchestrator].sender_max_unread` unread lines there
  (default 20, `CDAMUX_SENDER_MAX_UNREAD`, `0` = off), is not appended. The cap never
  refuses an `ask` / `error` (urgent lane) nor a line to the sender's own inbox (`cdamux run`
  heartbeats pile up there; its run-end line is sent once and never retried). Output
  `refused`, exit 2, hook log `refused`. The recipient's ack lifts both.

`needs_input` is never typed into: with turn hooks it is mid-turn by definition;
without them the status and the pane heuristic both hold the wake back.

**Presence** (ADR-023 rule 1). Pane quiet measures output, never human input. On top of
it, any typed paste — the wake line, an immediate `cdamux say`, the turn-end `msg drain`
— is held while a tmux client attached to the host session had a keystroke in the last
30 s (`[orchestrator].wake_presence_secs`, `CDAMUX_WAKE_PRESENCE_SECS`, `0` = off). The
signal is the newest `client_activity` of `tmux list-clients -t <session>`. The waker
retries after the rest of that window (`wake_plan` → `After(presence)`; a waker logs
`presence_held` once per hold, not per poll), so the line comes at most presence + quiet
after the last key. A held turn-end drain logs its own `presence_held` (src `say`) each
time it is held; its background retry logs none. A held `say` is queued, and a held drain leaves it queued; both start
a detached `cdamux msg drain --retry <id>` (one per orchestrator, 6 h cap) that sleeps
out the hold and pastes the oldest prompt once the orchestrator is at rest. No later turn
end is needed: the human's turn may end inside the hold, or their draft may never be
sent. The retry stops after one paste, on an empty queue, or when a turn runs (its `Stop`
drains). No attached client, or one quiet longer than the window: the rules above alone.

**Wake policy per kind** (ADR-018 amendment 2026-12-07). When a message may start a turn
depends on its kind:

| Kind | Wakes the recipient |
| --- | --- |
| `ask`, `error`, `answer`, `relay` | at once (the rules above) |
| `done` | once it is 5 min old (`[orchestrator].done_wake_secs`, `CDAMUX_WAKE_DONE_SECS`): several `done` in the window cost one turn |
| `report` | never on its own: it rides the next wake or prompt; 30 min ceiling (`report_wake_secs`, `CDAMUX_WAKE_REPORT_SECS`) |

`0` makes a kind immediate. The window runs from each message's `ts`; the inbox is due as
soon as one unread line is. While nothing is due the waker waits (`scheduled`), a turn end
hands nothing over (the status hook asks `cdamux msg due`, which prints the seconds left,
`0` = due, and logs `handover_held`), and the turn ends. The wake line's prompt takes the
whole inbox, due or not.

**Human turns stay human** (ADR-023 rules 2–3, Claude orchestrators only). The status
hook records `turn_kind` on an orchestrator's record at prompt submit: `wake` for the wake
line, `say` for a `[<label>] text` paste, else `human`. A `human` / `say` prompt gets one
digest line instead of the bodies — `inbox: <n> unread — <k> ask (<ids>), <k> error, <k>
done, <k> report` (the counts line of `cdamux digest`) — and acks nothing (`digest` in
the hook log). Its turn end hands the
inbox over only when an `ask` / `error` is unread; then the whole inbox rides, one cursor.
Any other kind, due or not: nothing handed over, `handover_held` logged with `turn_kind`,
the turn ends and the waker delivers them. A `wake` turn keeps the rules above (3 Stop
blocks at most). Workers (their spawn prompt and `send --enter` nudges are prompts too)
and other clients are unchanged. Cursor's undocumented
`additional_context` on `beforeSubmitPrompt` is deliberately **not** used for inbox
bodies: the wake line plus `cdamux msg read --ack` stays the only path (ADR-018).

Every pane send waits 300 ms between writes (before `Enter`). Cursor CLI reads keys that
land in one burst as a paste: `text`+`Enter` becomes a newline (nothing submitted).

Text always reaches the pane as a bracketed paste from a per-call buffer
(`paste-buffer -p -d`, deleted on failure too), never as `send-keys`; control characters
other than `\n` / `\t` are stripped so text cannot act as keys (`cdamux send` refuses them).

`msg send` prints `<msg-id> woken|scheduled|turn-end|inbox`. Message ids are
`m-` + 6 base36 chars of the second + 5 random ones (collide only within one second, 1 in
60 M per pair). Text holding control characters other than `\n` / `\t`, or over 2 KB,
is refused (exit 2).

`cdamux msg read [--agent id] [--ack] [--digest]` prints unread lines after the
ack cursor; `--ack` advances `inbox/<id>.cursor` to the end of the last complete line
read (a line still being written stays unread). Each line is appended with a single
`write(2)`, so concurrent senders do not interleave. `kind=ask` sets the sender
`blocked`; `kind=done` / `kind=error` set the sender `done` / `error` (a sticky status
is kept, except that a blocked agent's own `done` replaces `blocked`; `cdamux run` reports
a blocked run as `error`, which keeps it); `kind=answer` or `kind=relay` to a
`blocked` / `done` / `error` agent lifts it to `idle` and answers a pending ask (Fleet `◆ ask` badge).
A `relay` / `answer` to a `done` agent is delivered as usual and prints a note on stderr
(`… had finished (done N min ago); this restarts it on its whole history`): a new worker
with a short spec is often cheaper.

A human talks to an orchestrator, worker or agent with `cdamux say` (prompt pasted when idle, else queued
until a turn end) and answers a worker's ask with `cdamux msg answer`: see
[`say.md`](say.md).

### Orchestrator session (`cdamux orch`)

- `cdamux orch new [--agent X] [--path DIR|project] [--global] [--child] [--tier T | --model ID]` — tmux
  host with `role=orchestrator`, a fresh long-lived run under `$CDAMUX_HOME/runs/`,
  `$CDAMUX_AGENT_ID` and `CDA_ROLE=orchestrator` on the pane command (spawn and
  restore/respawn), and a first-turn boot prompt written to
  `$CDAMUX_HOME/prompts/<host>.md` and passed on the client command line like
  workers (paste-after only when the client has no CLI prompt flag). Points at
  skill `cda-orchestrator` (kit `skills/core/cda-orchestrator/`, linked by
  `install.sh`). `--global`: cwd `$CDAMUX_HOME/global`, `scope=global` in agent
  state, global boot prompt; at most one live global (a second call switches to
  it). `--child`: nest under the caller's global orchestrator (`$CDAMUX_AGENT_ID`
  must be `scope=global`); requires `--path` (directory or discovered project
  name); fresh run, project boot prompt, `parent` = caller, no `scope=global`
  (ADR-015 depth ≤ 2). `--path` / `--child` are incompatible with `--global`.
  Fleet spawn modal role *orchestrator* (`o`, then `g` for global) calls the
  same helper (modal does not expose `--child`). `--tier` / `--model`: as
  `worker spawn` below (ignored when a live global orchestrator is reused).
- `cdamux restart <orchestrator session> --fresh [--handoff FILE]` — the same
  orchestrator on a new conversation; see [restore.md](restore.md#fresh-conversation).
- Skill behaviours: spawn/track workers, relay (`@worker` forces; otherwise the
  orchestrator decides; one-line confirm), answer or escalate asks, never paste raw
  worker output, read reports by `ref`. See the skill file.

### Interactive workers (`cdamux worker`)

Requires `$CDAMUX_AGENT_ID` (caller must be an orchestrator session).

- `cdamux worker spawn <name> --prompt-file f [--agent X] [--here] [--repo <path|project>] [--web] [--planner] [--guard sandbox|text] [--from-wip] [--tier T | --model ID]`
  — tmux host with `role=worker`, `parent` = caller id, `run` = caller's long-lived run
  (minted if missing). Default: new git worktree `<root>/<run>/<name>` + branch
  `worker/<run>+<name>/<name>`, with `<root>` = `[worktrees].root` or `$CDAMUX_HOME/worktrees`
  (per-run, so two orchestrators can each spawn `api`). The branch starts from a fresh
  `origin/<default>` (`git fetch origin <default>`; default = remote HEAD, else `gh`,
  else cached `origin/HEAD`) with `--no-track`; the spawn line prints
  `base=<rev>@<commit>`. Each network call (`ls-remote`, `gh`, `fetch`) is capped at
  15 s; `ls-remote` and `fetch` are tried twice. Fetch failure or timeout (offline) falls
  back to the local default branch and prints a `warning:` line; no `origin` remote uses the
  current branch. `git worktree add` is capped at 30 s; after a timeout only, it is retried
  once with 60 s, after removing what the first attempt left. `--prompt-file` is required: a missing, empty or
  blank one is refused before anything is created. `--here` reuses the target repo root (no
  worktree) and is refused on the default branch or a dirty tree, with the command to type
  instead. `--repo`
  selects that repo: an existing directory (git toplevel) or a unique discovered
  project name (`cdamux projects`); without it, the caller's cwd repo is used. Worker
  state stores `repo` = target toplevel; the run's `repo` stays the orchestrator's.
  Client defaults to the caller's product name unless `--agent` is set. Every spawn
  prefixes the first message with a preamble built for that worker (see
  [Worker preamble](#worker-preamble)); `--prompt-file` content is appended. opencode's first message uses
  `--prompt`; other clients get a pane paste after launch. `--web` records `web: true` on the
  agent (restore keeps it, the spawn lifecycle item carries the record) and prints `web=on`
  (ADR-019 amendments 2026-12-07 / 12-08 / 12-14). Claude adds `WebSearch` and `WebFetch` to
  the rendered `allow`. Codex sets live web search and sandbox network. Grok (macOS) drops
  `--disable-web-search`, allows `WebFetch(*)`, and opens the proxy to any host name. Cursor
  gets `GROK_WEB_FETCH=1` and `--allow` for `WebFetch(*)` and `WebSearch`; without `--web`
  it gets `--disable-web-search` and `GROK_WEB_FETCH=0`. Refused for other clients.
  `--planner` (Claude only) lets the worker run `gh issue create`, records
  `planner: true` on the agent (restore keeps it; ADR-019 amendment 2026-12-11 (b)). A
  `cda-hook` that does not refuse `rm -rf` (older than cdamux) costs the worker its `rm` and
  by-path `foam-board.sh` rules. Every client (claude, cursor, opencode, codex, grok,
  antigravity) runs inside the cdamux sandbox by default (`--guard=sandbox`, ADR-028):
  no client is refused for lack of a guard and `--unguarded` is gone (an old `unguarded`
  key in config or on an agent record is ignored). `--guard=text` keeps the ADR-019 text
  guard for one release, Claude only. `[worker] guard` in the user config sets the default of
  the flag (`text` applies to Claude workers only). `[worker.projects."<main checkout>"] allow`
  adds command prefixes to that project's `--guard=text` Claude workers (ADR-019 amendment 2026-12-10).
  Matrix: `docs/client-parity.md`.
  `--from-wip` (Claude only, not with `--here`) hands the target checkout's uncommitted
  work to the worker: tracked changes and untracked files against its `HEAD`, ignored
  files left out, written as a 0600 binary patch `$CDAMUX_HOME/wip/<run>-<id>.patch` that
  the first message tells the worker to `git apply`. The checkout is only read (the
  snapshot uses a throwaway index). Refused before anything is created when the checkout
  is clean, when the patch does not apply on the worker's base, or when it would have to
  carry a submodule move or a nested repository. Local commits of that checkout are not
  part of the patch. The spawn prints the file count and the line that cleans the
  checkout, `git -C <path> stash push -u -m cdamux-wip-<name>`; run it once the worker
  has applied the patch. Patch files are not garbage-collected.
  `--tier small|medium|large|xxl` appends the client's flags from the kit tier table
  (`skills/core/cda-dev/config/tiers.tsv`, embedded as `cdamux/config/tiers.tsv`;
  `ORCH_TIERS_FILE` replaces it); `--model <id>` is the escape hatch
  (`--model <id>`, `-m <id>` for opencode / codex; plain ids only). The two exclude each
  other. An explicit choice **replaces** a `--model` / `-m` / `--effort` /
  `--variant` / `--reasoning-effort` already pinned on the configured command. No row for that client and tier,
  or an unreadable table → the spawn is refused before any side effect. The flags are
  stored on the agent record (`launch_flags`) and reapplied by `restore` / `restart`
  ([ADR-010](../../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)).
- `cdamux worker ls [--all]` — one line per **live** worker whose `parent` is the caller:
  `session<TAB>status<TAB>path`. `--all` adds the recorded workers whose tmux session is
  gone (status `dormant`); a killed or finalized record (no session name left) is never
  listed. Does not delete worktrees.
- `cdamux cost` / `cdamux proj cost` — cost fold of `usage` events by agent, task and day
  (price table `prices.tsv`, override in `$CDAMUX_HOME`); see [`events.md`](events.md).
- `cdamux measures --since <date> [--repo <dir>]…` — the weekly factory measures, read-only;
  see [`measures.md`](measures.md).
- `cdamux digest [--agent <id>]` (ADR-023 rule 4) — the orchestrator's status read, at
  most 1 KB: the rule-2 counts line (it names the unread ask ids), one
  `ask <id> · <worker> · <age> · <text>` line per due ask (unread, or a live worker's
  ask with no `answer` / `relay` back), then up to three `raise <subject> · <from> -> <to> · <class> · <age>`
  / `rerun <subject> · <tier> · <class> · <age>` lines (the caller's `tier decide` of the last day, ADR-024 §7), then one `worker <name> · <status> · live · <age> · unread <age> · last <kind> <age> · "<intent>" · PR #<n> <state> · checks <c> · $<cost> · awaiting <ask id>`
  line per **live** worker of the caller (v2, ADR-029). `unread` is the age of the oldest
  message that worker has not read, absent when it has read all. Only then come the
  unanswered, already read asks of dormant workers and one `dormant` line per dormant
  worker. When the live lines do not fit, they shrink to `worker <name> · <status> · live · <age> · unread <age> · awaiting <ask id>`;
  when that is not enough, they move up to follow the counts line, so the cut takes asks;
  and when they do not fit there either, they become `live: <name> [blocked] [unread <age>], …`
  lines (five names each). A child orchestrator of the caller has the same line shaped
  `orch <name> · …`; its asks are
  due asks like a worker's (#788). A reaped or killed worker (host
  cleared) is absent; age is the time since its record was last written. Intent, PR,
  checks and cost come from the open task the worker holds (`task.claim` owner = its agent
  id; each part only when present); without a task the PR comes from the cached `pr`
  field (no `gh`). `awaiting` names a due ask of that worker. Past the cap whole lines are
  cut from the end (`… <n> more line(s)`), so the counts line and due asks stay. Reads
  `agents/`, `inbox/` and the event log only: no ack, no reap.
- `cdamux task create|update|edge|claim|steer|plan` (ADR-029) — the write surface of the
  task graph; see [events.md](events.md) "Task graph". `cdamux proj tasks|board [--json]`
  and `proj rebuild` read the projections.
- `cdamux worker reap [--dry-run]` — permanently kills (as `worker kill`) the caller's
  workers, live or dormant, that are finished **and** have nothing left. Status `done`: a
  branch whose PRs are all merged or closed (`gh pr list --head`), or whose own commits are
  in the default branch, or no commit of its own, no PR and a clean tree (reviewer,
  planner, research), or a cwd that is not a git checkout. Without `done`, only when all its
  PRs are merged or closed, and the worker is at rest: dormant, or `idle` / `error` on a
  pane quiet for 10 min. The PRs are those of the checked-out branch and of the branch
  pinned at spawn; the latter is asked from the recorded repo when the worktree is gone,
  and an open PR there keeps even a `done` worker. Without `done`, the pinned branch needs
  a merged or closed PR of its own.
  **Never killed:** a `blocked` worker, or one without `done` that has an open ask; it is
  listed as `keep <host> (blocked: <ask id> unanswered <age>: <text>)`. Also kept: a live
  `working` worker, an open PR, an unreadable PR state, no `done` and no PR, unmerged own
  commits without a PR, uncommitted changes, a detached HEAD, a dormant worker when tmux
  cannot be listed. Records already killed are not listed. Prints
  `killed <id> <host> (<why>)` / `keep <host> (<why>)` and
  `worker reap: killed <n> of <m> worker(s)`; worktrees stay (`worker clean` later frees
  their build dirs, or the whole worktree when nothing is lost).
- `cdamux worker kill <id> --archive` — kill as usual, then move the record to
  `$CDAMUX_HOME/archive/agents/` (an `archive` lifecycle item follows `kill`; events stay
  in the journal). Read back with `cdamux archive ls [--json]` and
  `cdamux events --agent <id> --archived` (exit 1 if not archived). The worktree stays.
- `cdamux worker clean <id> --worktree [--json]` — remove that agent's worktree (live or
  archived record, its `cwd`) with a plain `git worktree remove`, the branch kept. Refuses
  (exit 1, one stderr line `worker clean: <id>: <reason>`; `--json` also prints
  `{"id","removed":false,"reason"}`) when: a tmux session runs in it or tmux is unreadable,
  uncommitted or untracked changes, a file marked `assume-unchanged` or `skip-worktree`, a
  submodule or nested repository in the index, a locked worktree, a commit on no
  remote-tracking ref, not a linked worktree. Success: `removed <path>` or `{"id","removed":true,"worktree","branch"}`.
- `cdamux worker clean [--dry-run] [--root DIR]...` — frees the disk finished work holds
  (ADR-017, amendment D2). Host only, from a shell or an orchestrator: exit 1 inside a
  worker sandbox, from a worker or a `cdamux run` agent, or with an unknown agent id. Worktrees are those under `<root>` (`<root>/<name>` or `<root>/<run>/<name>`), linked
  and on a branch, that cdamux (or the former bash harness) created: the `cdamux-managed`
  marker in the worktree's git dir (written by `worker spawn` and `cdamux run`), or a
  registry agent whose `cwd` is the worktree (or `<root>/<run>/<name>`); `repo` never
  counts. In this order, a worktree is:
  - **kept**: tmux cannot be listed, a tmux session runs in it or hosts one of its agents
    (whatever its status), or one of them is resumable (session restore record);
  - **finished**, when `worker spawn` created it for a worker (path `<root>/<run>/<name>` of
    its record, live or archived) and each agent that ran there is `done`, or ended
    otherwise more than 7 days ago: removed whole (`git worktree remove`, branch kept)
    when it is not locked, holds no submodule or nested repository in its index, has no
    uncommitted, untracked, `assume-unchanged` or `skip-worktree` file, no ignored file
    outside the build dirs (env, config, reports) and no commit missing from every
    remote-tracking ref; else only its build dirs go. An open PR does not matter. tmux and
    the state are read again just before each removal (a worktree or temp folder that no
    longer reads the same is kept);
  - **otherwise**, its build dirs go once the PR is merged or closed (`gh pr list --head`),
    or with no PR when an own commit is in the default branch. A worker that ended without
    `done` less than 7 days ago keeps them until then.

  Build dirs are the git-ignored `[worktrees].disposable` ones (default `target`,
  `node_modules`, `.nuxt`, `.output`), resolved inside the worktree. The pass also empties
  the temp folders of ended sessions (`$CDAMUX_HOME/sandbox/<host>/tmp`,
  `codex/<host>.tmp`; kept when the session is live or resumable, or its checkout is unknown
  or in use by any session, so a `--here` session of a busy checkout keeps its folder) and
  removes the private Nix caches of gone workers. No symlink is followed.

  `[worktrees].collect`: `auto` (default) only lists during the 7 days after the first pass
  (`logs/collect-first-pass`), then removes; `dry-run` only lists; `off` removes nothing.
  Output, one line each with its size: `would free|freed <size>\t<path>\t(<why>: <what>)`,
  `keep <size>\t<path>\t(<why>)`, then `worker clean: would free|freed <total> in N
  worktree(s) and M temp folder(s)`; `--dry-run` deletes nothing. Needs no
  `$CDAMUX_AGENT_ID`. A successful `worker spawn` starts it in the background
  (`$CDAMUX_HOME/logs/worker-clean.log`); `logs/worker-clean.lock` keeps one pass at a time.
  Spawn refuses when the worktree filesystem has less than `[worktrees].min_free_gib` free
  plus the checkout size (default 40, `0` = off) or when `df` cannot be read (ADR-017).
  A refusal for lack of space (exit 1, stderr) is the `low disk: …` line, then
  `Largest folders:` with up to five lines `<size>  <path>  (<why it is still there>)` over
  the worktree root, `<repo>/.orch/worktrees`, `$CDAMUX_HOME/sandbox/<host>` and
  `$CDAMUX_HOME/codex/`, then `Free space with:` / `cdamux worker clean`, and in parentheses
  why it would remove nothing now (first week, `collect`). Only listed worktrees are judged,
  so `gh` is asked at most five times. A `df` failure lists nothing.
- `cdamux worktree prune [--path DIR] [--dry-run]` — `git worktree prune`, host only: exit 1
  inside the cdamux or the Codex sandbox (`CDAMUX_BROKER`, `CODEX_SANDBOX*`), from a worker
  or a `cdamux run` agent, or with an unknown agent id; live worktrees a sandbox does not
  bind look deleted there. Prints git's lines, then
  `worktree prune: would drop|dropped <n> record(s)`. cdamux's own prunes (after a throwaway
  worktree, before a `run` worktree) are skipped in those sandboxes too. A sandboxed worker
  cannot write another worktree's record: its write set holds only its own git dir
  (`tests/bwrap_commit.rs`).
- `.orch/` — whenever cdamux creates it, `.orch/` is added once to the repo's
  `info/exclude` (shared by its worktrees); `.gitignore` is not touched.
- `cdamux worker peek <name> [--lines N]` — last N pane lines; also reads a child
  orchestrator of the caller (#788).
- `cdamux worker kill <name> [--subtree] [--orchestrator] [--force]` — permanent kill (see the
  kill table above): inside an agent only the caller's own workers, and only `done` /
  `idle` / `error` ones (Q23, every `--subtree` target too); `--force` adds `blocked`
  ones, on the maintainer's order only (`working` stays refused); a human outside any agent
  may name any agent (name, id or host), an orchestrator only with `--orchestrator`. A
  name or host matching several records is refused (pass the id). The tmux session is
  killed only when its `@cdamux_id` is the target (or unset), and only the target
  record is finalized — never the other records naming that host; a stale record
  whose host now runs another agent is finalized alone and the session survives. `--subtree` also kills every agent
  below it, deepest first. One `killed <id> <host> (finalized N agent(s), M run(s))`
  line each.

**Worker cap.** `[orchestrator].max_workers` counts `role=worker` agents with a live
host, status not `done`/`error`, whose parent orchestrator is still live (a worker of a
dead or archived orchestrator never holds a slot). `idle` keeps its slot for 10 min of
pane quiet (then only with an open ask). Dead panes (agent CLI exited; `ps` on macOS,
`/proc` on Linux) are reaped to `error` inside the cap check. A failed spawn removes
the worktree and branch it created, so the name can be retried.

**Long-blocked workers.** A worker `blocked` for 15 min gets its orchestrator one
`error` message (once per blocked episode, `blocked_alert_ts`; `error` so it wakes at
once, a `report` would wait; the worker's sticky `blocked` is kept). No timer: the check runs at
most once a minute (stamp `logs/blocked-alert.stamp`) on any pass that reaps panes
(Fleet refresh, `cdamux list`, `worker ls|spawn`, `restore`) and on `cdamux state
tick`, which the status hooks start detached on every status write.
`cdamux msg escalated <ask-id>` says the ask was passed on to the maintainer: it sets
`blocked_alert_ts` (and `escalated_ask`), so no alert is sent for it. Only the agent that
was asked, or a human outside any agent, may run it (a worker cannot silence its own
alert); unknown, answered, or superseded by a newer ask → exit 2. The worker's next ask
clears the mark and restarts the 15 min.

**Stuck workers** (ADR-023 guard 6b). The same pass checks every `working` worker: N
identical consecutive tool calls (hook log `tool` lines, `[orchestrator].stuck_repeat_calls`,
env `CDAMUX_STUCK_REPEAT_CALLS`, default 5; only while the last call is younger than the
quiet window, and only at a mean gap ≤ `stuck_repeat_max_gap_secs`, env
`CDAMUX_STUCK_REPEAT_MAX_GAP_SECS`, default 60, `0` = any pace: a `gh pr checks --watch`
re-run every 2 min past the Bash timeout is a poll), or a pane tail (last 20 lines, letters
only, so timers and spinners do not count) unchanged for M minutes while `turn` is
`running` (`stuck_quiet_mins`, env `CDAMUX_STUCK_QUIET_MINS`, default 20; clocks in
`logs/stuck-tails.json`). Either sends the parent one `error` from `cdamux-stuck` per
episode (`stuck_alert_ts` claimed under the record lock; a new run or a changed tail
starts a new episode). The worker's status is not changed. `0` turns a rule off. Each pass
also writes its verdict to `logs/stuck.json` (worker → episode start), which the TUI badge
reads and drops as soon as the record leaves `working`; the badge can therefore outlive a
worker that moved again until the next pass. The
status hook logs one `tool` line per worker tool call and kicks `state tick`, so the
check runs while a looping worker is the only active one. It sits next to the 15 min
reminder above and the ADR-020 silent-graph watchdog of runs (900 s without
pane output or log growth → one `report`, issue `blocked`); it watches interactive
workers, which neither covers.

**Unread messages** (ADR-018 amendment 2026-12-31). An inbox of a live agent that has been
due (see the wake policy above: a `report` is due only after 30 min) for
`[orchestrator].unread_delay_mins` (env `CDAMUX_UNREAD_DELAY_MINS`, default 10) with nothing
read gets **one** more wake, under the same safety rules as the first: a running turn or a
dialog is not typed into, the waker waits. After the same delay again, still unread, the
recipient's parent gets one `error` from `cdamux-unread` naming the recipient, the count
and the minutes, never the text. A recipient with no parent gets no inbox line: the `error`
goes to the events feed for the human ([events.md](events.md)). One repeat and one alert
until the recipient reads something (`inbox/<id>.watch`); no message is appended twice.

**Idle workers.** A worker with a parent and a live pane, whose status is not `done`,
`error` or `blocked`, whose `turn` is not `running`, with status and pane both unchanged for
`[orchestrator].idle_delay_mins` (env `CDAMUX_IDLE_DELAY_MINS`, default 15), gets its parent
one `error` from `cdamux-idle` per status episode. The status is kept. With unread messages
the unread rule speaks instead. cdamux does not see a client's own background tasks: one
that died without waking its agent shows here, as a worker that stopped without `done`, and
a long one still running on a silent pane is reported too. Per client:
[client-parity.md](client-parity.md#idle-worker-detection).

`0` turns either rule off. Hooks stop firing once every agent is quiet, so `msg send`,
`worker spawn` and each status write (`state append`) start `cdamux state watch` (hidden, one per home): it runs the
tick every minute while a live agent has an unread inbox not yet reported, or a worker could
still go idle, then exits. After a reboot the next of those three starts it again.

**One silence detector** (`watchdog.rs`, PLAN-679 slice 8; supersedes the ADR-020 timer for
`cdamux run`). An implement/fix hop is stopped (kill tree, `agent.exit.class = silent`, loop
rc 6, no verify and no next hop) when none of three signals moved for the bound: a `tool.call`
event of the run, log or pane bytes, or a file edited in the worktree (`.git`,
`node_modules`, `target`, `dist`, `.nuxt`, `.venv` skipped). A heavy-slot wait pauses the
clock. Bounds, one table (`watchdog::silent_ms`): `[run.watchdog] implement_secs` /
`fix_secs` (default 900), overridden by `ORCH_SILENT_GRAPH_SECS`; the interactive
row is `stuck_quiet_mins` above, which `stuck.rs` reads from the same table.

### Worker preamble

`worker spawn` builds the first message for the worker it starts
(`cdamux-core/src/preamble.rs`): the shared `prompts/worker-preamble.md` plus one
boundary text, `worker-preamble-sandbox.md` or `worker-preamble-text.md` (Claude under
`--guard=text` only). A worker reads only what applies to it:

| Depends on | What changes |
| ---------- | ------------ |
| Boundary | One publishing route: `cdamux worker push\|fetch\|pr-create` in the sandbox, `git push` and `gh pr create` under the text guard |
| Client | How `cdamux` is typed: by name, or by absolute path for Codex, Grok and a client not known to the preamble |
| `--web`, or an ACP agent with no `domains` | Network: the agent's own hosts, or any host on port 443 |
| Host OS (sandbox) | Linux: a server listens on the sandbox's own loopback, `nix develop -c` is named. macOS: neither |
| `--here`, unless in a linked worktree on the worker's own branch (sandbox) | No publishing route: the worker asks its parent to commit and publish |

Every text states what runs (dependencies, network, local server, browser) and asks to
keep the client's own worktree feature off. One golden text per client and boundary pair
is in `cdamux-core/tests/golden/preamble/` (`CDAMUX_UPDATE_SNAPSHOTS=1 cargo test`
rewrites them). The commands they quote are checked against that boundary
(`cda-hook/tests/worker_preamble.rs` for the text guard). `restore` and `restart` reuse
the prompt written at spawn.

### Read-only inspection (#388)

For local consumers (e.g. a bridge calling the CLI with `--json`); no caller scoping,
no auth, no network listener. Every JSON output carries a top-level schema `"v": 1`.

- `cdamux orch ls [--json]` — every `role=orchestrator` agent record, global first:
  `{"v":1,"orchestrators":[{id, host, scope: "global"|"project", repo?, status, live, parent?}, …]}`. `live` uses the
  same rule as `orch new --global` reuse (non-empty `host` + exact `tmux has-session`);
  stale records (empty or dead `host`) stay listed with `live: false`. `repo` comes from
  the run of a project orchestrator; `parent` is set on nested ones (`orch new --child`);
  `status` is `null` until reported. Human output: one TSV line per entry
  (`id host scope live|stale status repo parent`, `-` when empty).
- `cdamux list --json` — `{"v":1,"group_by","groups"}`: a leading `v` is added and
  orchestrator rows gain `scope` (`global`|`project`, from `agents/<id>.json`); other
  rows are unchanged.
- `cdamux capture <session> [--lines N] [--json] [--any]` — plain text of the session's
  active pane (`tmux capture-pane -p -J`, exact `=<session>:` target, then by pane id).
  `N` defaults to 40, range 1..=500 (outside → clap error, exit 2). Output is exactly
  the last N lines after dropping trailing blank pane rows (tmux `-S -N` also returns
  the whole visible pane; it is trimmed). Only sessions `cdamux list` shows, unless
  `--any` (any tmux session, exact name); unknown → exit 2; tmux missing or a tmux read
  failing → exit 1. `--json` prints `{"v":1,"session","pane","lines","text"}`, with
  `lines` = the count returned (≤ N). The command only runs
  `list-sessions` / `has-session` / `display-message -p` / `capture-pane` — it has no
  input path (`send-keys` is `cdamux send`).

### Spawn for remote callers (#617)

`cdamux spawn --path <p> [--agent <a>] [--account <label>] --json` (e.g. neomind Fleet)
prints one line `{"v":1,"session","id","agent","outcome":"spawned"}` and exits 0.
`agent` is the normalized label; `--agent shell` starts a plain terminal (it still gets a
cdamux `id`; `id` is `null` only when none could be minted). Under `--json` the path must
exist under a `[[projects.roots]]` entry (canonicalized), `--agent` defaults to
`[agents] default`, and there is never a picker, prompt or `switch-client`; `-i` with
`--json` is a usage error (exit 2). A refusal (no `--path`, path outside the roots,
unknown agent or account, tmux failure) exits 1 with one stderr line `spawn: <reason>`,
path words replaced by `<path>`. Without `--json`, `spawn` is unchanged (and also
accepts `--agent shell`).

### Rename for remote callers (#614)

`cdamux rename <old> <new> [--json]` renames a live tmux session (exact target), then
moves its restore record with `session_registry::rename`, which sets the agent's `host`
(the agent id never changes). `--json` prints one line
`{"v":1,"old","new","id","outcome":"renamed"}` and exits 0; `id` is the session's
`@cdamux_id`, `null` when it has none. A refusal exits 1 with one stderr line, no paths:
`rename: empty session name`, `rename: invalid session name (no dot, colon, slash or
control character)` (tmux maps `.`/`:` to `_`, the record maps `/`), `rename: no session
named '<old>'`, `rename: session name '<new>' is taken`, `rename: tmux rename-session
failed`. A record that cannot be moved after the tmux rename is a warning
(`rename: restore record not moved`), not a failure.

Opt-in hooks (`--cdamux-hooks`) inject an unread digest on turn-end (Claude `Stop`
`additionalContext`, Cursor `stop` `followup_message`) and on Claude
`UserPromptSubmit`. Cursor `beforeSubmitPrompt` cannot inject context — status
only; rely on `stop` + idle nudge. Details: [subagents.md](subagents.md).

## Config (`~/.config/cdamux/config.toml`)

See `config/cdamux.example.toml`. Fleet Settings `S` patches the file in place
(`toml_edit`): only changed keys are written; comments, ordering and unknown keys
are kept. Highlights:

- `[[projects.roots]]` — path + optional label.
- `projects.discover` — `flat` | `depth(N)` | `git_only`.
- `sessions.group_by` — `project | cwd | agent | group_path | none`. Fleet tree uses
  discovered projects when `project`; other values regroup top-level nodes (TUI `G` cycles
  the view and shows it as an unsaved Settings edit; `S` keeps it).
  Fleet omits projects/groups with **no tmux sessions** (full discover list: `cdamux projects`, or the New session modal `n`).
- **Preview** — `tmux capture-pane -p -e -S -<n>` in the sidecar (snapshot, not a live PTY;
  no `-E -1`, which blanks panes with `history_size=0`). CLI renders ANSI via `ansi-to-tui`;
  **Enter** attaches for full interactive tmux. Session status prefers
  `$CDAMUX_HOME/agents/<id>.json` (`status` field, written by opt-in hooks via
  `cdamux state append`); transitional `@cdamux_state` is next; else pane heuristics
  from `now - #{window_activity}` (tmux has no `pane_idle_time`). Unknown idle → Idle
  (fail closed). The pane **text** is read for prompts only when needed (ADR-030
  decision 5, `Caps` of the adapter): never for a stream client (`acp`), and not for
  `claude` / `codex` once a hook wrote `turn` on the record (their hooks report
  `needs_input`; hooks are opt-in and cdamux writes `status` itself). `factory`
  keeps the pane check: it runs as a TUI when spawned without a prompt file.
  Every other client, Cursor (no Trust/Auto-review hook; pre-exec events write
  `turn`) and unknown ones included, can become `needs_input` from the pane, also
  over a reported `idle`/`working`. Activity-based `working` / `idle` is unchanged.
  Reported `working` with a quiet
  pane past `daemon.working_warn_seconds` (default 600) shows `working ⚠` without
  rewriting state. A live tmux host whose pane is only a shell / `mise` / `direnv`
  (agent CLI exited or never started) is marked `error` and the parent is inboxed
  — not left as `working`. `done` / `error` / `blocked` stick until the next prompt submit (an `answer` also clears `blocked`).
- **Agent tag** — spawn sets `@cdamux_agent` (legacy `@ccmux_agent`); Fleet session rows
  and Preview chrome show that label, or `—` when unset.
- **Session links** — spawn sets `@cdamux_role` (`agent`/`shell`/`orchestrator`/`worker`);
  fork also sets `@cdamux_parent` (source session). `@cdamux_run` carries an orch run id.
  All three come from the one `list-sessions -F` call. Fleet nests a session under its
  parent (any depth, `l`/`→` expands, `h`/`←` collapses); a dead parent
  or a parent cycle leaves it at the top of its project. A session also joins the project
  (or web group) of its tree root, so a worker whose worktree sits outside the orchestrator's
  project (default `$CDAMUX_HOME/worktrees`) still nests under it (`tree_roots`, shared by the
  Fleet tree and `group_sessions`, which the tailnet web renders). `role=orchestrator` uses glyph
  `◎`. Unread inbox count shows as `✉N`; a worker with an unanswered `ask` shows `?`.
  Fleet composer Enter on a pending-ask row sends `cdamux msg` `kind=answer` (same on the
  tailnet web send form via `"kind":"answer"`). Non-session children (orch workers, CLI
  sub-agents) are `ChildRow`s with a `PreviewSource` (`Pane` / `FileTail` / `None`).
  Decision record: [ADR-007](../../foam/decisions/ADR-007-cdamux-session-hierarchy.md).
- **tmux workers** — with `ORCH_TMUX=1` (default), orch runs a worker's agent in a detached
  session `orch-<run>-<worker>` carrying the three options above (`@cdamux_role=worker`); the
  worker Agent under `$CDAMUX_HOME/agents/` gains `tmux_session` and `log`. A live session
  previews its pane, otherwise the Worker row tails the log (64 KiB bound). Without
  `ORCH_TMUX` Worker rows have no pane preview.
- **Steps** — each worker Agent has `phases` (`{phase, started_at}`);
  `cdamux-core::orch_steps` maps them to implement / verify / review / CI / PR with state and
  duration. Shown under the node detail in the Graph view and as a list in the Worker sidecar.
- **Agent** — a worker may also carry `cli`, `model`, `effort`, `tier` (ADR-010; all
  optional, older files parse). The Worker row ends with `[cli·tier]`; the sidecar leads with
  `cli·tier model effort`. `GET /v1/orch-status` passes them through. Read-only.
- **Refresh** — `refresh.rs` is the one scheduler: injectable-clock intervals, `$CDAMUX_HOME`
  runs/agents parsed when their mtime moves, session chrome fetched only for a session row,
  redraw only when something changed.
- `sessions.attach_mode` — `mirror | exclusive` (tmux `-d`), same semantics as skzv.
- `daemon.listen_tailnet`, `daemon.tailnet_port`.
- `[agents.cursor]` command override (kit: `cursor-agent`).
- `[agents.<id>].enabled` (default `true`, written only when `false`; ADR-022) — the
  Settings `[agents]` checkbox. A disabled kind leaves `configured_agent_ids`, so the
  New session modal and the `cdamux spawn` picker stop offering it; explicit `--agent`
  and restore still resolve it. `agents.default` must stay checked (Settings refuses
  the uncheck; save validation rejects the file). Each row shows the resolved
  executable and the `cdamux doctor` PATH verdict, probed on refresh, not per frame.
- `[notes]` — per-project markdown (local files only, ADR-004):
  - Default file: `<project>/.cdamux/notes.md`.
  - Optional `central_root` → one `{slug}.md` per project path under that directory.
  - CLI: `cdamux notes list|show|edit` (`show --render` uses **pulldown-cmark** for terminal output).
- **Fleet side tabs** (ADR-034): **Preview** and **Graph**, switched with `Tab`
  or a click. The Preview chrome box shows the session's PR (number, state, title) and
  issue as OSC 8 links. Fleet does not browse `foam/` or show the board: read project
  documents in their own app, and the board with `cdamux board`.
- **Graph**: focus (around the Fleet selection) or global (every unfinished task and
  live agent, one lane per project); `v` switches, global is the default when the
  selection has no node. Full screen (`g`): `f` cycles the global filter (all, active,
  blocked and asks), `+` / `-` change the card size.
  An unfinished task is hidden when no live claim or owner holds it and its run ended
  (`run.end`) or its claim lapsed (PLAN-1005); a task never claimed of no ended run stays.
  A live agent stays on the unfinished task it owns after the claim lapsed, so it is
  counted once.
- **Cost and events**: rows and cards show the agent's amounts as `cdamux proj cost` does
  (per unit; tokens only shows none), the summary line today's total (UTC). `r` reads the
  log once and shows the last 20 events of the row or card.
- `[graph] done_hours` (default 6, `0` hides them; in Settings): how long a finished
  task stays on the global graph. Finished tasks linked only to each other are counted
  in the lane header. `runs/*.json` files are not read by the global view. An agent
  without a task is shown only while its tmux session exists.
- `[open]` — the external app for foam documents. `app`: `fluffmind` (default) |
  `system` | `custom`; `custom_command`: words (quotes group) with `{path}`, `{dir}` and
  `{heading}`. Both keys are in Settings. Fleet `e` opens the selected repo's `foam/`,
  `E` its `foam/board/`, and a click on a foam `.md` path in the Preview opens that file.
  - A path is opened only when it resolves (symlinks and `..` included) inside a
    discovered project or one of its git worktrees.
  - The app gets an argument list, never a shell line, and no terminal. The lookup and
    the launch run off the UI thread; an app still running after 3 s counts as opened.
  - `fluffmind` runs `fluffmind open <path>`; when that fails, the Fluffmind app (macOS,
    file not selected) or `xdg-open` (Linux). The status line says what was opened.

## Session naming

v0: follow skzv convention optionally (`c-<project-basename>`) for interoperability
with existing sessions; document collision rules when same basename under different roots.

## Home session

Dashboard mode (`cdamux` with no subcommand) launched **outside** tmux runs
`tmux new-session -A -s cdamux cdamux`. That starts the server (so continuum can
restore when configured) and keeps a full-screen dashboard session that never
appears in Fleet / Sessions / `list_tmux_sessions`. When the home pane runs a
plain shell (tmux-resurrect / continuum restore it with the default shell over the
stale screen), `ensure_home_session` respawns it with `cdamux` — on outside-tmux
entry and before a kill. Killing the session the client is on switches to this home
session first. The kit template sets
`detach-on-destroy on` — not `next`/`previous`, which on tmux 3.7.x exit the
whole server on any `kill-session`, even one with no client attached. Host configs
(e.g. a nix-darwin `/etc/tmux.conf`) may set `next` again on every server start, and
agents run bare `tmux kill-session`, so `neutralize_detach_on_destroy` flips those
values to `on` (and leaves them) whenever cdamux creates a session (spawn, restore,
home, nav) and before `kill_tmux_session`; orch's `ORCH_TMUX=1` path does the same.

## Navigator session (ADR-014)

`cdamux nav` ensures a dedicated `cdamux-nav` session (hidden from Fleet like home)
running `cdamux nav --in-session`. Opening it uses `switch-client` only — never
`join-pane` into agent sessions — so agent pane counts stay unchanged. Example bind
`M-n` toggles; `@cdamux_nav_return` remembers the previous session for `q` / toggle
back. `cdamux sidebar` (join-pane, #321) is deprecated and redirects to `nav`.
Alt-P popup is unchanged.

Wide layout (#1013): from 160 columns the tree takes 38 columns and the graph of the
selected row (Fleet's Graph tab) the rest; below, the tree alone, and no graph is
loaded or refreshed. The layout follows a terminal resize and keeps the selection.
A click on a tree row activates it as before; a click on a card only selects it.
`v` and `p` act as on Fleet's Graph tab. The graph is drawn by the navigator process,
so no agent pane is split or joined.

## Nested tmux

When `$TMUX` is set (popup or inner session):

- Use `tmux switch-client -t <session>`.
- **`--pick`**: exit CLI with code 0 immediately after successful switch.
- Full dashboard TUI: stay running (popup `M-p` unchanged; outside-tmux entry
  uses the home session above).
- Dashboard opens on the client's current session (project unfolded). Creating a
  session from the `n` modal switches the client to it; in a popup (no
  `TMUX_PANE`) the dashboard then exits so the popup closes.

## TUI look

Colours come from named roles in `crates/cdamux-cli/src/theme.rs`; the rules (roles, borders, badges, glyphs,
density) are in [`../DESIGN.md`](../DESIGN.md).

## API sketch (v0.2)

| Endpoint | Method | Purpose |
| -------- | ------ | ------- |
| `/v1/health` | GET | Daemon version, tmux reachable |
| `/v1/sessions` | GET | List with state + group fields |
| `/v1/sessions/:id/pane` | GET | Tail of pane (text) |
| `/v1/sessions/:id/send` | POST | Keys / line + optional enter |

Auth: tailnet only (bind to Tailscale IP, unspecified addresses refused) plus required
shared token `CDAMUX_TAILNET_TOKEN` or the minted `~/.config/cdamux/tailnet-token` / header
`X-Cdamux-Token`; `send` only to `@cdamux_id` sessions (ADR-019);
no public internet in v0.2.

Operator curl examples: [tailnet-api.md](tailnet-api.md).

## Relationship to ai-dev-kit

- Lives at `cdamux/` until extract (ADR-004).
- `aitools/` ships **cdamux** via `nix build .#cdamux` and `cda.aitools` modules.
- Orch worktrees stay `.orch/worktrees/` (no auto-bridge, ADR-003). cdamux spawn may
  create worktrees under `[worktrees].root` in `config.toml` only when the operator
  toggles worktree mode in the Fleet modal (`cdamux worktree list` inspects links).
- Fleet **reads** `$CDAMUX_HOME/runs/` and `$CDAMUX_HOME/agents/` (hard cut #252): one
  graph file per run, workers as Agents with matching `run`. Project rows and
  `GET /v1/orch-graph?repo=` take the newest live run (`&run=` picks one);
  `GET /v1/sessions/:id/orch-graph` binds only via that session's `@cdamux_run`
  (#335). A run row (`ChildKind::Run`) nests under a live session only when that
  session's `@cdamux_run` claims it; unclaimed live runs (headless, dead host, or
  name-only orphan after recreate) sit under the project. The session sidecar and
  Graph view show `@cdamux_run` only — never a name-matched live fallback.
  The `Graph` side tab and the full-screen view (`g`) draw `cdamux-core::focus_graph`
  (#1010): the focus node of the selected row, what it waits for on the left, what waits
  for it on the right, siblings dimmed. Nodes are the tasks of the projection and the
  agent records that own no task, an edge `(before, after)` means `after` waits for
  `before` (a parent agent waits for its workers), and `runs/<id>.json` is read only for
  a run that owns no task. `TaskFeed` folds the log from its last position, only while a
  graph is visible; the graph is rebuilt each interval since a claim lease lapses with
  time alone. `p` pins the focus.
  Execution lives in cdamux (ADR-031 and ADR-033, reversing ADR-005): `cdamux run --repo R
  --issue N` starts the worker, runs the implement / verify / fix loop, opens the PR and ships
  it (verifier, review gate, CI watch, merge of a meta PR), appending every fact to the log
  first ([`run.md`](run.md)). Frontier, `gate-batch`, `--watch` and the queue drain are
  `cdamux run` too. The former bash harness is removed (#767).
- **Restore registry** ([ADR-009](../../foam/decisions/ADR-009-cdamux-session-restore-registry.md)):
  spawn and fork write `$CDAMUX_HOME/sessions/<session>.json`
  (`/` → `_`, atomic tmp + rename; home session and orch workers excluded). A snapshot
  for restore only, never read for liveness. Closing / renaming from cdamux removes /
  renames the file; an external kill keeps it. The stable agent id (`cdamux_id`) is
  not renamed with the session. `claude` spawns get `--session-id <uuid>`, recorded as
  `agent_session_id`. API in `cdamux_core::session_registry`: `record`, `load`,
  `load_all`, `remove`, `rename`, `set_agent_session_id`. Schema:

  ```json
  {
    "name": "c-proj",
    "cwd": "/home/me/dev/proj",
    "agent": "claude",
    "agent_session_id": "1772424a-d356-4b01-b206-647737b3def4",
    "cdamux_id": "a-7f3k2",
    "parent": null,
    "role": "agent",
    "layout": "single",
    "created_ts": 1793894041,
    "updated_ts": 1793894041
  }
  ```

  `agent`: product client or `shell`; `role`: `agent` | `shell` | `orchestrator` |
  `worker`; `layout`: `single` | `horizontal` | `vertical`; `agent_session_id`,
  `cdamux_id` and `parent` may be `null`; timestamps are Unix seconds.
- **Restore** (`cdamux restore <name>` / `--all` / `--last-orch`, `cdamux_core::restore`): recreates a
  recorded session that has no live tmux session of that name, through the spawn path
  (same name, cwd, layout, `@cdamux_agent` / `@cdamux_role` / `@cdamux_parent`), never
  switching the client. The primary pane runs the agent's `resume` template
  (`[agents.<id>].resume`, `{id}` = `agent_session_id`; defaults: claude
  `<command> --resume {id}`, cursor `<command> --resume={id}`, opencode
  `<command> --session {id}`, pi none). No id, an id with characters outside
  `[A-Za-z0-9._-]`, or no template → the plain agent command (fresh conversation; a fresh
  claude gets a new `--session-id`, recorded). Shell entries reopen a shell. A resumed
  record keeps its id and `created_ts`. Live sessions are skipped; a missing cwd is an
  error and the record is kept. A Claude, Codex, Grok or Cursor worker's spawn branch is
  pinned on its agent doc (`branch`): restore and `restart` refuse it when the record has
  none (spawn a new worker) or when `HEAD` is on another branch (switch it back, then
  restore). `--all` restores parents before children and skips
  records whose agent reported `done` / `error` (`skipped (agent done or error; …)`; restore
  it by name to revive it). `--last-orch` prunes unrestorable agent stubs (not `runs/`) then
  restores a live `scope=global` orch if one is up, else the newest recorded global orch,
  plus every `working` / `needs_input` session and the sessions above them, with or without
  a global record (`login_targets`, reboot oneshot). Restoring an
  **orchestrator** by name also restores its workers (registry `parent` host links and
  agent-state `parent` ids), minus `done` workers, parents first — same per-session status lines and exit 1 if
  any fail. One line per session (`restored`, `fresh (no id)`, `fresh (no resume command)`,
  `skipped (live)`, `error: …`). API: `restore_one`, `restore_targets`, `restore_subtree`,
  `last_global_orch_record`, `resume_command`, `parents_first`, `dormant(records, &live_names)`.
- **Dormant rows** (Fleet): the dashboard caches the registry in `StatusCache`
  (`refresh_registry`: re-read only when the `sessions/` dir mtime moves, no tmux call
  per row). Records with no live tmux session (home excluded) render as dimmed `◌ name
  dormant · agent cwd` rows (`TreeRow::Dormant`) nested under the live (or dormant)
  session they were forked from (`parent`), else after the live rows of the project
  holding their cwd (longest path; non-`project` `group_by` and project-less cwds → the
  unassigned list); the tailnet web lists no dormant rows; a project with only dormant records keeps its node. Waiting-only
  hides them. `Enter` restores the row (`restore_targets` — orch expands to workers),
  `x` twice forgets it (`session_registry::remove`); any other key cancels the pending
  forget.
- **Restart** (`cdamux restart <name>` / `--all` [`--force`], `restart_plan`): for each
  live recorded session, kill (`kill_tmux_session`, record kept) then `restore_one`.
  Skipped: dormant records (use `restore`), the home session, shell entries, and
  busy sessions — reported `working` in `agents/<id>.json`, or transitional
  `@cdamux_state` of `running` / `active` / `working` / `busy` — unless `--force`.
  Parents first, the current client's session last. Killing the session the
  CLI runs in would hang the CLI up, so that one is handed to a detached
  `nohup cdamux restart <name> --force` (own process group,
  `CDAMUX_RESTART_DETACHED=1`, output appended to `$CDAMUX_HOME/restart.log`);
  the client lands on the next session (`detach-on-destroy`) and is not switched back.
  One line per session (`restarted, <restore label>`, `skipped (<reason>)`,
  `restarting in the background (current session)`, `error: …`); exit 1 if any failed.
  `restart <orchestrator session> --fresh [--handoff FILE]` swaps `restore_one` for
  `restore_fresh`: same record, new conversation, boot prompt + handoff
  ([restore.md](restore.md#fresh-conversation)).
- CLI sub-agents come from the per-session ledger fed by hook adapters
  (sub-agent rows under a session): [subagents.md](subagents.md). Hooks are opt-in
  (`./install.sh --cdamux-hooks`, or Nix `cda.aitools.cdamux.hooks.enable`).

## Open design choices

| Topic | Options | Default proposal |
| ----- | ------- | ------------------ |
| tmux socket | User default vs `-L cdamux` | User default v0 (see existing `c-*` sessions) |
| Status source | Reported vs heuristics | **`$CDAMUX_HOME/agents/<id>.json`** wins; transitional **`@cdamux_state`** next; else pane heuristics. Pane `needs_input` still overrides reported `idle`/`working` (Cursor). Quiet reported `working` past `daemon.working_warn_seconds` → `working ⚠` (display only). Live host + shell/`mise` pane → `error` + parent inbox (not ignored). Rust `may_overwrite` stickiness deferred to slice 2/3 (hooks use `cda-hook` `ledger.rs`) |
| TUI stack | ratatui vs skim in `--pick` | skim-style minimal v0, ratatui dashboard v0.1 |
