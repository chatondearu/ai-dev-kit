# Events feed (`cdamux events`, schema `v: 1`)

A read-only, append-only feed to **follow orchestrators** from outside cdamux
(e.g. a chat bridge): worker messages to an orchestrator, agent status changes,
the orchestrator's own replies to the human and the end of each worker's / agent's
turn-end text — prose only, no tool detail.
Backing store: the `$CDAMUX_HOME/events.jsonl` journal (ADR-011 §2). Local CLI
only: no network listener, no access control (callers enforce who may read).

```bash
cdamux events --since 0 --json                 # replay every retained item
cdamux events --follow --since <cursor> --json # replay after cursor, then stream
cdamux events --agent a-xxxxx --json           # one orchestrator (and its workers)
cdamux events --orchestrators --json           # msg / reply / human + orchestrator status
```

Without `--json` each item prints as one short human line
(`<cursor> <type> <who> <first text line>`). `--since` defaults to `0`.

## Items

One JSON object per line. Every item has:

| Field | Meaning |
| ----- | ------- |
| `v` | Schema version, `1`. New optional fields may appear without a bump; a removed or retyped field bumps it. |
| `cursor` | Opaque string; pass it back as `--since`. Today a sequence number that keeps counting across rotation. |
| `type` | `msg`, `status`, `lifecycle`, `reply`, `agent_reply`, `human`, `delivered`, `board.card`, `board.scope`. Ignore unknown types. |
| `ts` | Unix seconds. |

| `type` | Fields | Written when |
| ------ | ------ | ------------ |
| `msg` | `id, from, to, kind, text, ref?` (the inbox line), `needs_human` on every `ask` (`false`) and `elevate` (`true`); a line with `answered_by` has no `text`, see [Closed asks](#closed-asks-answered_by-653) | `cdamux msg send` appends to an **orchestrator's** inbox (role `orchestrator`); worker inboxes are not mirrored. Not every kind: a `report` is never journaled, and a `done` only when its **sender is an orchestrator** (a project orchestrator's one `done` per batch). A worker's `done` is intermediate: its `status` item is in the feed, its text is folded into the orchestrator's `reply` (ADR-018 amendment 2026-12-07). `ask`, `error`, `answer`, `relay` are always journaled. `from` is not always an agent: the `error` of a [background merge](merge.md#background-merge) comes from `merge-pr<N>`, a stuck, unread or idle worker alert from `cdamux-stuck`, `cdamux-unread` or `cdamux-idle`. An unread alert about an agent with no parent is in this feed **only** and carries `no_inbox: true`: `to` is that agent and nothing is appended to its inbox |
| `status` | `agent, status, prev, role?, parent?, turn_id?, tool_only?` | Any agent write changes the value — `state append`/`set` (hooks, `msg send` side effects), finalize, dismiss, kill, reap; `prev` is `null` for the first one. Emitted under the agent record lock, so journal order matches write order. Also an orchestrator turn that ended with **no assistant prose**: `tool_only: true`, its `turn_id`, and `status` = `prev` = the recorded status (no change) — see [Client coverage](#client-coverage-for-reply). |
| `lifecycle` | `agent, event, role?, parent?, host?` | `event`: `spawn` (record created by a spawn), `finalize` (sweep, dismiss or kill turned the agent `error`; at most one per agent), `dismiss` (Fleet / nav `d`), `kill` (Fleet / nav `x`, `worker kill`), `archive` (record moved to `archive/` by gc, dismiss or `migrate-home`). The matching `status` item comes first. |
| `reply` | `agent, text, turn_id, truncated?` | An orchestrator's turn ends (`Stop` hook) with assistant prose: the **text blocks** of the last turn joined by a blank line — no thinking, tool calls or tool results. Never written for a turn without prose. |
| `agent_reply` | `agent, role, parent?, text, turn_id, truncated?` | The turn of a `worker` or `agent` ends with assistant prose. Same source as `reply`, but `text` keeps the **end** (the last 8 KiB): `truncated: true` means the start was cut. A turn without prose writes nothing. Nothing mid-turn. |
| `human` | `id, agent, from, text, role?, parent?, by_agent?` | `cdamux say` accepted a human prompt for agent `agent` (`id` = the `say` message id), whether it was pasted or queued — see [`say.md`](say.md). `role` / `parent` only when the target is a worker or agent. `by_agent`: an agent ran it (only possible for an orchestrator target). |
| `delivered` | `id, agent, role?, parent?` | That `human` prompt (same `id`) was pasted into `agent`'s pane: at once by `say`, or later by the turn-end drain of a queued prompt. At most one per `id` unless a killed drain pasted it twice. Always after its `human` item. Best effort (fail-open journal write): a `human` without a `delivered` is *probably* still queued — the [hook log](#hook-log-cdamux_homelogshookslog) (`pasted` by id) is authoritative. |
| `board.card` | `card, column, foam_status, live, pr?` | Agent status write: foam status, attached live status, or column of the projection changed. `cdamux board refresh`: foam status differs from the previous resume index (`board-index.json`, ADR-021) — not live status or column alone. `card` is the snapshot id (`{project}:{slug}`). `ts` is unix seconds. `GET /v1/board` does not emit. |
| `board.scope` | `card: null, scope` | No longer emitted: it came from the Fleet Board tab, removed by ADR-034. Older journals still hold it. |

Gap: `foam-board.sh` claim and `set-status` stay git-only. A foam-only edit emits `board.card` on the next `cdamux board refresh`, not at the git commit.

Changes since the first `v: 1` (additive, no bump): `delivered` items; `status` items with
`tool_only` / `turn_id` (a tool-only turn used to be a `reply` with text `tool-only turn`);
exit code 3 for a refused cursor; `events --follow` reads incrementally; `board.card` / `board.scope` (ADR-021).
Fewer `msg` items since 2026-12-07 (no bump: no field removed or retyped): `report` and a
worker's `done` are no longer mirrored, so a client shows one digest per batch (the
orchestrator's `reply`), asks and errors, not every worker line. A client that wants a
per-worker "finished" signal reads the `status` item (`status: "done"`).

Example:

```json
{"v":1,"cursor":"42","type":"msg","ts":1795000000,"id":"m-ab12c","from":"a-w1","to":"a-or1","kind":"ask","text":"Which schema: v1 or v2?"}
{"v":1,"cursor":"43","type":"status","ts":1795000000,"agent":"a-w1","status":"blocked","prev":"working","role":"worker","parent":"a-or1"}
{"v":1,"cursor":"44","type":"status","ts":1795000400,"agent":"a-w1","status":"done","prev":"working","role":"worker","parent":"a-or1"}
{"v":1,"cursor":"45","type":"reply","ts":1795000700,"agent":"a-or1","text":"Worker w1 opened PR #12; checks are green.","turn_id":"5f1c…"}
```

### Closed asks (`answered_by`, #653)

When an `ask` or `elevate` sent to an orchestrator is answered, the feed gets one line per ask
it closes (additive since 2026-12-28, no bump):

```json
{"v":1,"cursor":"46","type":"msg","ts":1795000800,"id":"m-cd34e","from":"a-or1","to":"a-or1","kind":"answer","ref":"m-ab12c","answered_by":{"id":"a-or1","role":"orchestrator"}}
```

- `ref` is the closed ask's id: **match on it**, together with the presence of `answered_by`.
  `id` is the answer message, so one answer that closes several asks (no `--ref`) repeats it.
- `to` is the orchestrator that was asked; `from` is `answered_by.id`, so a human's answer
  never shows as the orchestrator's (the worker's inbox line is still `from` that orchestrator).
- `answered_by.role` is the agent's recorded role (`orchestrator`, `worker`, `agent`), or
  `human` for an answer from outside any agent: `id` is then the `--from` label of
  `msg answer`, or `human` for a reply typed in Fleet or sent through the tailnet API.
- There is no `text`: the answer stays in the worker's inbox. A client that echoes messages
  skips this line; the text of a `msg answer` is in its `relay` line (same `ref`), which holds
  only the outcome for an `elevate`.
- Exception: when `answered_by.id` equals `to`, the asked agent answered itself
  (`msg answer` run inside it). There is **no** `relay` line, so do not wait for one: the
  text is only in the worker's inbox.
- A `relay` that answers an ask (see [say.md](say.md)) closes it too; `kind` is still `answer`.
  A `relay` or `answer` with no ask id in `--ref` closes **every** open `ask` of that worker to
  its sender, one line each; never an `elevate`.
- An ask nobody answers has no such line, even once its worker is `done` or gone. Asks
  answered before this change have none either.
- Other lines may carry the same `ref` without `answered_by`: the `relay` copy of
  `msg answer`, and the inbox line of an answer sent to an orchestrator.

### Filters

- `--agent <id>`: items whose `agent`, `to`, `from` or `parent` is `<id>` — an
  orchestrator's replies, its inbox traffic and its workers' status and `agent_reply`.
- `--orchestrators`: every `msg` / `reply` item, `human` / `delivered` items of
  orchestrators, and `status` / `lifecycle` items of agents whose role is
  `orchestrator`. Never an `agent_reply`.

## Cursor semantics

- `--since <c>` prints items with a cursor **strictly after** `c`; `--since 0`
  prints every retained item. Re-running with the last printed cursor prints nothing
  until a new item lands.
- `--follow` keeps reading until killed: one full read, then every 500 ms only the
  lines appended to the live segment (one `open` + `fstat` when nothing changed). A
  rotation or a replaced journal falls back to a full read from the last printed cursor.
- Reading never changes any inbox ack cursor (`msg read --ack`) or agent state.
- **Refused cursor — exit 3**, stderr starting with `events: cursor refused: ` (stable
  prefix; pinned by `tests/events_cli.rs`). Nothing is printed for a refusal at start;
  under `--follow` the items already printed stay valid. Two reasons, after the prefix:
  - `cursor N expired: oldest retained item is M; replay with --since 0` — older than
    the oldest retained item;
  - `cursor N is ahead of the journal (last item L); was it reset? …` — journal
    deleted or `CDAMUX_HOME` reset, also when it happens while following.
  A client resynchronises with `--since 0`. Only exit 3 means "drop my cursor".
- Exit 2: malformed `--since`. Exit 1: any other failure (I/O on `$CDAMUX_HOME`, …) —
  retry with the same cursor; never treat it as a refusal.

## Retention and caps

- Two segments: `events.jsonl` (live) rotates to `events.1.jsonl` once it reaches
  2 MiB, replacing the previous one — so 2–4 MiB of history is retained.
- `agent_reply` lines do **not** count towards that 2 MiB, so workers never shorten the
  other history. Their retention is best effort: when the live segment holds 2 MiB of
  them, the oldest are dropped down to 1 MiB (no cursor is refused for it, the client just
  never sees them). Each of the two files may thus reach about 4 MiB.
- `msg.text` follows the inbox cap (line ≤ 2 KB). `reply.text` and `agent_reply.text` are
  capped at 8 KiB (cut on a character boundary) with `truncated: true`; a `reply` keeps the
  start, an `agent_reply` the end.
- Writers are fail-open: a journal error never fails `msg send`, a state write or a
  hook; that item is lost (a `reply` turn is then left unrecorded and retried at the
  next turn end). A line torn by a failed write is skipped by readers; the next item
  starts on its own line.

## Client coverage for `reply` and `agent_reply`

The status hook (`cda-hook status`) calls `cdamux events reply <agent-id>` with the
hook payload on stdin at turn end, for agents whose role is `orchestrator` (`reply`),
`worker` or `agent` (`agent_reply`; a record without a role counts as `agent`).
cdamux reads `transcript_path` (last 512 KiB), finds the last user line holding text,
and keeps the assistant text after it. The transcript can lag the `Stop` hook: when
the payload's `last_assistant_message` is not the end of that text (or there is no
transcript), the reply is `last_assistant_message` alone. When that message is empty
and the transcript is missing or has no assistant text, the turn is a **tool-only
turn**: one `status` item with `tool_only: true` (no `reply`, no text), written under
the agent record lock. `generation_id`, when the client sends one, is the `turn_id`.
A turn already recorded (same `turn_id`, kept as
`last_reply_turn` in the agent record) is not written twice. The hook allows 1s;
on timeout it retries once without `transcript_path` so the journal still gets a line.

| Client | Turn-end text |
| ------ | ------------- |
| Claude Code | Yes: `Stop` hook + transcript. |
| Claude Code, sandboxed worker | Yes, but only the last assistant message: the broker drops transcript paths. |
| Cursor | `stop` hook, from the transcript. None without a matching one (an orchestrator then gets a tool-only `status`), so none for a sandboxed worker. |
| Codex, Grok, Antigravity | Not verified: the same adapter runs on `Stop`, and text appears only if their payload carries `last_assistant_message`. |
| opencode | No: its turn-end event carries no text. |
| Print-mode runs (`cdamux run`) | Only if the client runs its `Stop` hook there; otherwise see the v2 `agent.turn` events below. |

Gaps: a turn whose prompt sits more than 512 KiB back in the transcript keeps only
the assistant text in that tail. If Claude continues a turn after `Stop` (a hook
blocked it), the continuation yields a second `reply` / `agent_reply` holding the turn's
full text.

## Event log v2 (`$CDAMUX_HOME/log/`, journal `v: 2`)

The source of truth of [ADR-027](../../foam/decisions/ADR-027-event-log-source-of-truth.md).
Every writer appends through one path, `cdamux log append`; the `v: 1` feed above is
unchanged and every item it carries is also appended here (mapped, see below).
Status of the migration: the appender, the journaling of every `msg` kind and `msg.ack`,
and the run writers (`run.start`, `run.end`, `agent.spawn`, `agent.status`) are in;
the `task.*` commands, the `tasks` / `board` projections and the `usage` event with the
`cost` projection (below) are in; so are the `proj` snapshot fold, the `agents/` / `inbox/` /
`runs/` cache writers and `events --v1` (below). The `v: 1` file is still the default feed
of `cdamux events`; `--v1` reads the same feed from the log.

```bash
cdamux log append --type run.start --run r1 --client orch \
  --idem run.start:r1 --data '{"mode":"ready-pickup"}'   # prints the seq
cdamux log append --type msg --data @msg.json             # payload from a file
```

Fail-open: a busy lock (500 ms budget) or an I/O error prints `log append: not written: …`
on stderr and exits 0. Exit 2 is a usage error (bad `--type`, `--data` not a JSON object).
`--agent` defaults to `$CDAMUX_AGENT_ID`; `--client` to `cdamux`.

Layout: `log/events.jsonl` (live, `O_APPEND`, one `write(2)` per line), sealed
`log/events.<first-seq, 9 digits>.jsonl`, `log/events.lock` (held by the appender only),
`log/idem/<00-ff>.jsonl` (idempotency keys of the retention window, one file per key-hash
bucket so an append reads 1/256 of them; rebuilt from the segments when `idem/` is
missing). A segment seals at 8 MiB or at the first append of a new UTC day. Retention is
30 days **and** coverage: a sealed segment is kept while `proj/snapshot.json`'s cursor
(absent = 0) is older than its last `seq`, while it holds the `task.create` of a task with
no terminal `task.update`, and always for the newest one (it carries the `seq` counter).
Before pruning, a seal keeps the [weekly measures](measures.md#weekly-snapshots) of ended weeks.

One JSON object per line, at most 16 KiB:

| Field | Meaning |
| ----- | ------- |
| `v` | `2`. Additive fields never bump it. |
| `seq` | Strictly increasing across segments, assigned under the lock. |
| `id` | ULID (26 chars). |
| `ts` | Unix **milliseconds**. |
| `type` | Dotted lowercase, e.g. `msg`, `agent.status`, `run.start`. Readers ignore unknown types. |
| `actor` | `{agent?, client?, role?, pid}`. |
| `task?` `run?` `repo?` `cause?` `idem?` | Scope, causal link, idempotency key. |
| `data` | Type-specific payload. |

Types: `task.create|edge|update|claim|release|steer`, `agent.spawn|status|turn|exit|archive`,
`msg`, `msg.ack`, `msg.answered`, `msg.alert`, `msg.refused`, `tool.call`, `usage`, `verify.start|end`, `review.verdict`,
`pr`, `lock`, `queue`, `run.start|end`, `human`, `delivered`, `board.card`, `board.scope`,
`tier.decide`.
The payload of each is the audit §5.1 table; only the ones listed under "Written by" below
are produced today.

| Written by | Events |
| ---------- | ------ |
| `msg.rs` `append_message` (every inbox, every kind, `report` included) | `msg` (`idem: msg:<id>`), `msg.ack` on `msg read --ack` (`idem: msg.ack:<id>`) |
| every `v: 1` feed item (`events::emit`) | `msg`; `status` → `agent.status`, or `agent.turn` when `tool_only`; `reply` → `agent.turn`; `agent_reply` → `agent.turn` with `feed: agent_reply`; `lifecycle` → `agent.spawn`, `agent.archive`, or `agent.exit` (`kill` / `dismiss` carry `class: killed`); `human`, `delivered`, `board.card`, `board.scope` unchanged |
| `lock.rs` `acquire_run` (`cdamux run`, `cdamux run drain`) / `acquire_merge` (`cdamux merge`) | `lock` `{name: run\|merge, action: acquire\|release\|wait\|refuse, path, holder}`; `run` = the holder's run id; `holder` = the `/proc` scan line, empty when none. Files: `.orch/orch.lock` (+ `.run`, or `.orch/orch.lock.d/{pid,run}` without `flock(1)`), `.orch/merge.lock` |
| `queue.rs` (`cdamux run --queue`, the holder's drain) | `queue` `{action: enqueue\|claim\|drop\|drain, job: {id, mode, issues[], pr, requester}}` with `repo`: `enqueue` = a job written (or a dead run's claim requeued, `requeued_from`); `claim` = a holder took it (`run` = that run); `drop` = it left without running (rejected to `bad/`, every id owned elsewhere or held by an open blocker; `reason`); `drain` = its last worker ended. |
| `merge.rs` (`cdamux merge`) | `pr` `{action: update\|checks\|mergeable\|merge\|secrets, number, head, allowlist, …}` with `repo`: `secrets` `{ok: false, findings}` = a [secret](secrets.md) refused the merge; `update` = a behind PR rebased and published (`from` = the old head); `checks` `{state}` = CI on the new head; `mergeable` `{mergeable, ok}`; `merge` `{ok, reason?}`, the only one with an idempotency key, `pr.merge:<repo>#<n>:<sha>` (success only). `lock {name: merge}` events come from `lock.rs` above. See [`merge.md`](merge.md) |
| `secrets.rs` (`cdamux worker push\|pr-create\|note`, run by the broker) | `tool.call` `{tool, decision: deny, rule: secret, findings: [{path, line, form, fingerprint, commit?}]}` with `repo` = the worktree and `actor.agent` = the worker; never the value. See [`secrets.md`](secrets.md) |
| `run_loop.rs` / `cdamux run` | `run.start`, `run.end`, `agent.spawn` (once per agent), `agent.status` (once per phase and run) |
| `cdamux tier decide` (`escalation.rs`) | `tier.decide` `{subject, from, to, class: spec\|effort\|capability}`, `actor.agent` = the parent (ADR-024 §7); a refused decision writes nothing |
| `cdamux task ...` (`task.rs`) | `task.create`, `task.update`, `task.edge`, `task.claim`, `task.steer` |
| `verify.rs` (`cdamux verify`, the run loop, `cdamux merge`) | `verify.start` `{level: slice\|pr\|gate, heavy, cmd_ref, cmd?}`, `verify.end` `{…, rc, class: ok\|product\|hostlab\|infra, log_ref, detail?}`. `hostlab` covers the bash classes lab-up, lab-down, compose, containers, daemon (`detail` names which); `infra` = the command could not run at all, or `cdamux merge` killed it before it exited (`detail`: `time limit reached` or `stopped by a signal`). `cause` of the end is the start |
| `run_loop.rs` (`cdamux run`) | `agent.exit` `{rc, class: ok\|infra\|quality\|steered\|silent\|killed}`, one per hop. `infra`: non-zero exit without `.orch/agent-ok`; `silent`: stopped by the watchdog; `steered`: stopped by a steer; `killed`: Fleet kill or dismiss. `quality` is in the vocabulary but a failed verify is not an agent exit: it shows as `verify.end` `class: product` and the stop message `quality: verify failed; parent decides the next tier` |
| `run_steer.rs` (`cdamux run`) | `task.steer.ack` `{steer, consumed_by}`: one per `task.steer` (`idem: task.steer.ack:<id>`); `consumed_by` = the run id, or `dropped` for a steer that landed outside an implement/fix hop. A `.orch/run/<wid>.steer` file becomes a `task.steer` `{via: file}` and is removed |
| `heavy.rs` (verify of a `heavy` command) | `lock` `{name: heavy, action: acquire\|wait\|release, path, holder}`: the slot files of ADR-026 plus these events; a `wait` pauses the silence clock |

An `answer` `msg` also carries `reply_to` (the ask it closes, copied from `ref`); an `ask` or
`elevate` carries `needs_human`. A closed ask is one `msg.answered`
`{id, from, to, ref, answered_by: {id, role}}` (`idem: msg.answered:<ask id>`), with the fields
of [Closed asks](#closed-asks-answered_by-653); `events --v1` prints it as that feed line.
A feed line with `no_inbox` (an unread alert about an agent with no parent) is one `msg.alert`
`{id, from, to, kind, text, no_inbox}` (`idem: msg.alert:<id>`): never folded into an inbox.

### Task graph (ADR-029)

A task id is a ULID; `github_issue` and `card` are attributes, so a task exists without
GitHub. An edge `from → to` of type `depends` means `from` waits for `to`.

| Command | Effect |
| ------- | ------ |
| `task create --title T [--github-issue N] [--card SLUG] [--run R] [--body\|--body-file]` | `task.create` (prints the id); each `Blocked by: #n` line of the body becomes a `depends` edge, once, here |
| `task update ID\|--card SLUG [--status --title --message --pr --pr-state --checks --cost]` | `task.update` (merge); `--card` targets the open task of a foam card (exit 1 when none); `foam-board.sh set-status <id> done` calls it with `--status done` (fail-open), which lifts the `Blocked by:` gates on that card's issue |
| `task edge FROM TO [--type depends]` | `task.edge` |
| `task claim ID\|--card SLUG --title T [--owner] [--lease-secs 3600]` | `task.claim` with a lease, decided under the append lock; exit 3 when another owner holds a live lease. `--card` claims the open task of a foam card, creating it first; `foam-board.sh claim` calls it when `cdamux` and `$CDAMUX_AGENT_ID` are present |
| `task steer ID TEXT` | `task.steer` |
| `task plan FILE [--run R]` | one `task.create` per plan task, one `depends` edge per `deps[]` entry; a bad plan (unknown dep, cycle) writes nothing; a retry with the same `--run` reuses its tasks |
| `task frontier [--repo DIR] [--gh-repo OWNER/REPO] [--json]` | one line per pending, unclaimed task: `ready N`, `waiting N BLOCKER` or `cyclic N` (`N` = issue number, else task id). Blockers no task answers to (`#n`, `owner/repo#n`) are read through `gh`; when it cannot answer, the task waits as `missing:<ref>` (fail closed). Reasons are checked by `tests/frontier_cli.rs`. Stacked PRs: a task waits until its blocker is `done`; no auto-rebase (#282) |

Projections (folds of the log, never stores): `cdamux proj tasks [--json]` lists tasks with
`blocked_by`, the non-terminal tasks they wait for (a `#n` ref that names no task gates
nothing: it could never become terminal; an `owner/repo#n` ref always gates here, and only
`task frontier` can clear it, through `gh`). `cdamux proj board [--json]` joins tasks and the
latest `board.card` per card (git stays the cross-machine truth for cards, ADR-021); a task
without a card is in `ready`, `in-progress`, `done`, or `backlog` while blocked. The Fleet
graph tab falls back to the projection of a run (`tasks` of that `run`) when
`runs/<run_id>.json` is absent; `cdamux proj rebuild` writes the missing `runs/*.json`
(same shape, never overwriting a file). `cdamux digest` reads the same projection.
`cdamux proj locks [--json]` is the fold of `lock` and `queue` per repo (`locks` in
`proj/snapshot.json`): the run and merge holders (`acquire` until `release`) and every queued or
claimed job. `.orch/orch.lock*` and `.orch/queue/` are its cache: delete `proj/` and the next
call folds the log to the same holders and jobs. A holder killed with SIGKILL writes no
`release`: it shows until the next `acquire` of that lock.

### Snapshot, caches and the v1 view (ADR-027 decisions 2, 3, 4, 6)

`cdamux proj` (no subcommand) folds the events after `proj/snapshot.json`'s cursor, rewrites
the snapshot and writes the cache files that are **missing**: `agents/<id>.json`,
`runs/<id>.json` (a node per agent of the run; runs that own tasks come from `proj rebuild`),
`inbox/<id>.jsonl` plus `inbox/<id>.cursor` (byte offset past the last `msg.ack`ed line).
An existing file is never overwritten: live writers hold richer records than the log. Delete
`proj/`, `agents/`, `inbox/`, `runs/` and the same files come back. The snapshot holds
`cursor`, `writers` (last `seq` per `actor.client`, else `actor.agent`), `agents`, `inbox`
and `runs`; a snapshot ahead of the log (reset home) is dropped. Any reader of the fold
(`refresh`) writes a snapshot only after 500 newly folded events, so retention (which
honours its cursor) moves forward without a write per read.

`cdamux events --v1 [--follow] [--since SEQ] [--agent ID] [--orchestrators] [--json]` prints
the `v: 1` items rebuilt from the log (the inverse of the mapping above): `cursor` is the
event `seq`, so cursors have gaps for types v1 never carried (`task.*`, `usage`, …). Like
the file feed it carries only orchestrator inboxes (no `report`, no message to a worker).
`--since` ahead of the log or older than the oldest retained `seq` exits 3.

### `usage` and cost (ADR-030)

One `usage` event per turn, appended through `cdamux log append --type usage`. The agent
is `actor.agent` (`--agent`), the task the envelope's `task` (`--task`), both when known. A
`cdamux run` agent's `usage` also carries `data.repo`, the main checkout it worked on.

| `data` field | Meaning |
| ------------ | ------- |
| `turn_id?` | Turn the usage belongs to |
| `model?` | Model id; the key of the price table |
| `input`, `cached`, `output` | Token counts: `input` is the **uncached** input, `cached` the cache reads |
| `unit` | `usd`, `tokens` (no money reported), `credits` or `acu` |
| `amount?` | Cost in `unit`; absent when `unit` is `tokens` |
| `source` | `result` (client's final result), `hook`, or `estimate` (computed from the price table) |
| `role?`, `tier?` | Role and tier name (`pinned` for a fixed model). A `cdamux run` print run sets them; else they are read from the agent record |

**Writers.** `cdamux run` runs (issue, `pr-fix`, headless) ingest the stream of every role.
An interactive Claude worker's `Stop` hook runs `cdamux events usage <agent>`, which reads what
its transcript gained (one `usage` per model, `source: hook`, priced by the table; cache writes
count in `input`). For a `--guard=sandbox` worker the broker does it, reading only under the
worker's client home. Not recorded: subagent transcripts.

**Unknown.** A `usage` with neither counts nor an amount means nothing was reported. A run
whose client prints no usage cdamux reads (other interactive TUIs, custom agent commands)
writes one that always counts. `worker spawn` writes one with `pending: true`, which counts
only until the same agent, role and tier report. `cost` shows `unknown` (JSON: `null`,
`unreported: N`), never zero. A row with an amount but no tokens also has `unknown` (`null`)
token counts, without `unreported`.

```bash
cdamux log append --type usage --agent a-w1 --task 696 \
  --data '{"model":"gpt-5-codex","input":120000,"cached":40000,"output":3000,"unit":"tokens","source":"hook"}'
cdamux cost [--since 2026-12-01] [--by agent|task|day|role|tier|role-tier] [--json]
cdamux proj cost    # same report; the name of the projection
```

**Estimate.** A `usage` event with `unit: tokens`, no `amount` and a model found in the price
table is written as `unit: usd`, `amount`, `source: estimate`. An unknown or missing model
is written as given: tokens, no amount, no error. An event that already carries an amount is
never repriced. `prices.tsv` (`model<TAB>input<TAB>cached<TAB>output`, USD per million
tokens) ships in `cdamux/config/`; rows of `$CDAMUX_HOME/prices.tsv` win per model and add new
ones. The kit prices are list prices: override the ones you pay differently.

**Projection.** `cost` sums `usage` events per (UTC day, agent, task, role, tier); `--by` and `--since`
(a UTC date) regroup that table, and every unit is summed apart (`usd`, `credits`, `acu`), so
mixed clients never add up to a meaningless number. A missing agent or task shows as `-`.
The cache `$CDAMUX_HOME/proj/cost.json` holds its own cursor, so a read folds only new
events; delete `proj/` (or reset the log) and the next read folds the log again to the same
result. It is not `proj/snapshot.json`: only that file lets retention drop segments.

### Print-mode streams (`cdamux adapter ingest`, ADR-030)

```bash
claude -p --output-format stream-json --verbose "…" | cdamux adapter ingest --client claude --agent a-w1 [--task 699]
```

Reads a client's line-delimited JSON on stdin and appends it through the log path above
(the thin wrapper `cdamux run` will replace by an in-process call). Unknown event types,
unknown fields and non-JSON lines are ignored; exit 2 for an unknown `--client`. Each event
has an `idem` key from the agent, the stream's `session_id`, the line number and the event,
so ingesting a stream again appends nothing. Prints `appended N, duplicate M`.

Claude (`stream-json`), in stream order:

| Line | Events |
| ---- | ------ |
| `system/init` | `agent.turn` `{phase: start, session_id, model}` |
| `assistant` | `agent.turn` `{phase: end, turn_id, text, truncated}` for its text (3000 characters kept); one `tool.call` `{tool, tool_use_id, decision: allow}` per `tool_use` block |
| `result` | a `tool.call` `{decision: deny}` per `permission_denials[]`; one `usage` when the result has a `usage` block (`unit: usd`, `amount` from `total_cost_usd`, `source: result`; tokens only when the cost is missing); `agent.exit` `{class, subtype, num_turns, duration_ms}` |

`agent.exit.class` (ADR-024): `ok` for `success`, `quality` for `error_max_turns`, `infra`
for anything else. `user` lines (tool results) produce no event.

Codex (`codex exec --json`; the stream session is its `thread_id`):

| Line | Events |
| ---- | ------ |
| `thread.started` | `agent.turn` `{phase: start, session_id}` |
| `item.completed` `agent_message` | `agent.turn` `{phase: end, turn_id, text, truncated}` |
| `item.completed` `command_execution`, `file_change`, `mcp_tool_call`, `web_search` | one `tool.call` `{tool: shell\|apply_patch\|mcp:<server>.<tool>\|web_search, decision: allow}` |
| `turn.completed` | one `usage` `{unit: tokens, source: result}` (`input` is `input_tokens` minus `cached_input_tokens`), then `agent.exit` `{class: ok}` |
| `turn.failed` | `agent.exit` `{class: infra, error}` |

The stream names no model: the tokens are priced as `gpt-5-codex` in `prices.tsv`, so the
log turns the `usage` into `unit: usd`, `source: estimate`. Reasoning items, `item.started`,
`error` lines and unknown item types produce no event. Interactive workers keep
`codex resume <id>`; the native `--sandbox workspace-write` stays off the launch line until
the nesting live check (#741), the launch line keeps `--sandbox danger-full-access` and `-a never`.

Factory (`droid exec -o stream-json`):

| Line | Events |
| ---- | ------ |
| `system`, `message` | `agent.turn` |
| `tool_call` | `tool.call` `{decision: allow}` |
| `tool_result` with `isError` | `tool.call` `{decision: error}` |
| `completion` | one `usage` `{unit: credits, amount: usage.factory_credits, source: result}`, then `agent.exit` |

Gemini (`gemini -p … --output-format stream-json`):

| Line | Events |
| ---- | ------ |
| `init` | `agent.turn` `{phase: start, session_id, model}` |
| `message` (assistant) | `agent.turn` `{phase: end, text, truncated}` |
| `tool_use` | `tool.call` `{tool, tool_use_id, decision: allow}` |
| `tool_result` | `tool.call` `{tool_use_id, phase: result, status}` |
| `result` | one `usage` `{unit: tokens, source: result}` from `stats` (`input` is `input_tokens` minus `cached`; priced as `usd`, `source: estimate` when the model is in `prices.tsv`), then `agent.exit` `{class: ok\|infra, status, duration_ms, tool_calls}` |

Gemini hooks (`SessionStart`, `SessionEnd`, `BeforeTool`, `AfterTool`) map to `agent.status`
and `tool.call` `{phase: before|after, decision}`; the usage of every adapter lands in the
same `cost` projection, one unit apart.

### ACP client events (ADR-030)

`cdamux_core::acp` drives an ACP agent over stdio (protocol version 1, `PROTOCOL_VERSION`)
and emits these events with `actor.client: acp`. `run_turn` is one prompt turn then the end;
`Conn` keeps one session open for many turns. `cdamux acp run` (the pane bridge of an `acp`
worker, `acp_run.rs`) starts the agent, sends the first prompt and then one turn per line
typed into the pane: `tool.call`, `usage` and `agent.turn` per turn, one `agent.exit` when the
agent ends (stdin closed, or a turn failed). Tested against a fake ACP agent.

| ACP message | Event |
| ----------- | ----- |
| `session/update` `tool_call`, `tool_call_update` | `tool.call` `{id, title?, kind?, status?, decision?}`; `status` is `pending`, `in_progress`, `completed` or `failed` |
| `session/request_permission` | `tool.call` `{id, status: permission, decision: allow\|deny}`; `decision` also rides on the later `tool.call` events of that call |
| `session/update` `usage_update` | one `usage` per turn, from the last update of the turn, emitted just before `agent.turn` (updates are cumulative, so only the last counts), with `source: result`: `unit: usd` + `amount` when the update carries a cost, else `unit: tokens` with `input` = `used` |
| prompt `stopReason` | `agent.turn` `{phase: end, stop_reason}`, then (the agent's end) `agent.exit` `{class, stop_reason, session_id}`: `end_turn` → `done`, `cancelled` → `killed`, anything else → `failed` |
| `session/load` replay (updates before the load response) | nothing: past turns are not re-emitted |
| pipe closed before the turn ends | `agent.exit` `{class: infra}` |

**Permission policy.** A request is allowed when it names at least one path (`locations[].path`,
`rawInput.path|file_path|filePath`) and every path is inside the write set; otherwise it is
denied, so a request with no path fails closed. Paths are compared lexically (`..` cannot
climb out of a root). `plan`, `subagent_update`, `compaction_update` and unknown update kinds
are ignored; the agent's `fs/*` and `terminal/*` requests get a "method not found" error.

## Hook log (`$CDAMUX_HOME/logs/hooks.log`)

Not part of the feed: a local debug trace of every delivery / hand-over decision, so a
prompt, message or reply that never showed up leaves a reason. One JSON object per line,
`{ts, src, agent, decision, …}`, with ids, kinds and counts only — **never message
text**. File `0600` in a `0700` dir; past 256 KiB it moves to `hooks.log.1` (replacing
it), so at most ~512 KiB. Writers are fail-open. No compatibility promise on the
decisions; for humans and `jq`, not for clients.

| `src` | `decision` (extra fields) | Writer |
| ----- | ------------------------- | ------ |
| `say` | `delivered` / `queued` (`id, status, idle, host`) | `cdamux say` |
| `say` | `pasted` / `not_ready` / `paste_failed` (`id`) | paste of a queued prompt (`say`, turn-end drain) |
| `answer` | `answered` / `relay_failed` (`id, ask, worker`) | `cdamux msg answer` |
| `msg` | `woken` / `scheduled` / `turn-end` / `inbox` (`id, kind, from`; `agent` = recipient); `refused` (`kind, from, why`): nothing appended — the line repeats the sender's newest unread one (same kind, text and ref), or the sender already holds `[orchestrator].sender_max_unread` unread lines (default 20) in that inbox — never for an `ask` / `error` or a line to the sender's own inbox (ADR-023 guard 6a); `msg send` prints `refused` and exits 2 | `cdamux msg send` |
| `reply` | `reply` / `tool_only` / `duplicate` / `unwritten` (`turn_id`) | `cdamux events reply` (turn end) |
| `hook` | `stop_handover` (`ids`), `stop_block_cap` / `handover_ack_failed` / `handover_held` (`unread`, `turn_kind?`; held = only `done` / `report` lines not due yet, wake policy, or no `ask` / `error` after an orchestrator's `human` / `say` turn, ADR-023), `prompt_handover` (`event, ids`), `digest` (`event`, `turn_kind?`), `followup_digest`, `reply_retried_without_transcript`, `reply_failed` (`exit, timeout?`), `drain_failed` (`timeout`) | `cda-hook` `status.rs` / `ledger.rs` |
| `hook` | `tool` (`tool, sig`): one per tool call of a worker (Claude and Codex `PreToolUse`, Cursor `postToolUse`, opencode `tool.execute.before`; none yet for Antigravity, see `client-parity.md`); `sig` is 12 hex of a SHA-1 of the tool name and input, never the input. The stuck detector reads these (ADR-023 guard 6b) | `cda-hook` `ledger.rs` `log_tool_call` (from `status`, `subagent opencode`) |

```bash
jq -c 'select(.agent=="a-xxxxx")' "$CDAMUX_HOME/logs/hooks.log" | tail
jq -c 'select(.id=="m-…")' "$CDAMUX_HOME/logs/hooks.log"   # where did my prompt go?
```
