# Orchestration v2 study — shared board, pull vs push, context budget

#architecture #cdamux #research #cost

Owner question (2026-12-07): is a v2 redesign of the orchestration system
(cdamux core + `orch.sh` + msg / wake) more relevant than incremental fixes to
v1? Decision card: [[../board/orch-v2-decision|orch-v2-decision]]. ADR draft:
[[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] (proposed).
Study only; no code changed.

## TL;DR

1. **No v2.** The blackboard already exists (`$CDAMUX_HOME` agents / runs / inbox, foam cards, `GET /v1/board`); readers already **pull** state. Messages carry only what needs a turn.
2. The pain is **when a wake is typed**: the waker watches pane *output*, never human *input*, and the owner's own prompt drags the whole inbox along.
3. A scheduled pull (reconcile loop) costs more here: each orchestrator turn is billed on its whole conversation, so an empty tick is the worst case.
4. Keep edge-triggered wakes, make them **presence-aware** (tmux `client_activity`), keep human turns human (digest line, not bodies), add one cheap read (`cdamux digest`).
5. "Don't step on each other" is already guaranteed: worktree per worker, one writer per record, O_APPEND inboxes, per-repo flocks, one card = one file, push guard. A board-as-bus would add git conflicts.
6. Recommendation: **Option A**, three S slices, each shippable alone (ADR-023). Not B (`done` as state: marginal), not C (daemon + rewrite of ADR-011 §4 / ADR-018).
7. Do not build: a cdamuxd reconcile loop, scheduled polling turns, a markdown work board per orchestrator, asks through git, draft detection in the pane.

## 1. The system today (v1)

### 1.1 Stores: what is already a blackboard

| Store | Writer | Reader | Sync | Conflict rule |
| ----- | ------ | ------ | ---- | ------------- |
| `agents/<id>.json` | the agent's own hooks and cdamux, under the record lock | Fleet, `worker ls`, board snapshot, waker | local | one writer per record (ADR-011 §2) |
| `runs/<id>.json` | `orch.sh` via `cdamux state` | Fleet, `/v1/orch-*` | local | one writer (the run) |
| `inbox/<id>.jsonl` + `.cursor` | any sender, single `O_APPEND` write ≤ 2 KB | the recipient (`msg read --ack`, hooks) | local | append-only; reader owns the cursor |
| `events.jsonl` | `msg send`, status writes, `Stop` hook (`reply`) | external bridge (Neomind), `cdamux events` | local | append-only journal |
| `foam/board/*.md` | workers and reconcile, through PRs | `foam-board.sh`, `board refresh` | **git** | one card = one file (ADR-016) |
| `board-index.json` | `cdamux board refresh` | orchestrator dispatch turns | local cache | rebuilt, never authoritative |
| `GET /v1/board` / `board snapshot` | computed on read | Fleet Board tab, phone | none | projection (ADR-021) |
| git worktree per worker | that worker only | PR reviewers | git | push guard: own branch only (ADR-019) |

Everything except the inbox is **pulled**. The inbox is the only push, and
only its **wake** is intrusive.

### 1.2 Message flow

```mermaid
flowchart LR
  subgraph today["Today (ADR-018, 2026-12-07)"]
    W[worker] -- "msg send ask/done/error (≤2 KB)" --> I[(inbox/orch.jsonl)]
    I -- "hold: ask/error now · done 5 min · report 30 min" --> K[waker]
    K -- "pane output quiet 60 s → types 📨 N + Enter" --> P[orchestrator pane]
    O[owner typing] -. "draft submitted with the wake line (#402)" .-> P
    O -- "own prompt" --> P
    P -- "UserPromptSubmit: whole inbox, due or not" --> M[orchestrator turn]
    M -- "Stop: block ≤3× with ≤8 KB bodies" --> M
    M -- "reply" --> E[(events.jsonl)] --> N[Neomind / owner]
  end
  subgraph proposed["Recommended (ADR-023)"]
    W2[worker] --> I2[(inbox)]
    I2 --> K2[waker]
    K2 -- "pane quiet 60 s AND no client keystroke 30 s" --> P2[orchestrator pane]
    O2[owner] -- "own prompt" --> P2
    P2 -- "UserPromptSubmit: one digest line; bodies only on 📨" --> M2[turn]
    M2 -- "cdamux digest / msg read --ack when needed" --> I2
    M2 -- "Stop after a human turn: only due ask/error" --> M2
  end
```

### 1.3 Where tokens go (orchestrator side)

| Item | Size | Source |
| ---- | ---- | ------ |
| A wake line | ~15 B typed, but **one full turn on the whole conversation** | `msg.rs` `wake_text`; ADR-018 amendment context |
| Bodies handed over per hook call | ≤ 8 000 B of inbox JSON (+ ~95 B framing per line) | `ledger.js` `takeUnread`, `formatMessages` |
| Stop-hook continuation | up to 3 × 8 KB per turn | `ledger.js` `MAX_STOP_BLOCKS` |
| Owner's own prompt | the whole unread inbox, due or not | `status.js` UserPromptSubmit; `docs/architecture.md` |
| Boot / rotation | 461–568 B boot + ~250 B + handoff ≤ 64 KB | `restore.rs` `restart --fresh` (ADR-009) |
| Dispatch turn | `board-index.json` read, spec files written | skill `cda-orchestrator` Turn budgets |
| Worker spawn | 1 551 B preamble + spec on the command line | `worker.rs` `compose_worker_first_prompt` |
| Worker wake by `relay` / `answer` | one turn on the worker's whole history | skill Relay section |

The dominant cost is the **number of turns**, not bytes per message. ADR-018
(2026-12-07) already cut turns by holding `done` and `report`; ADR-009
`restart --fresh` caps conversation length. What remains is turns started at
the wrong moment and bodies injected into human turns.

### 1.4 Where the owner gets interrupted (code facts)

1. **Waker paste.** Idle = `now - window_activity` (pane output), then
   `paste-buffer` + `Enter`. A draft left untouched 60 s is submitted with the
   wake line appended (`tmux.rs` `send_to_session`; `msg.rs` `wake_plan`;
   ADR-018 consequence; #402 ghost text makes draft detection impossible).
2. **`cdamux say`** pastes after 10 s pane quiet, same draft merge (`say.rs`,
   `docs/say.md`). Turn-end `drainSay` pastes one queued prompt right after
   `Stop`.
3. **Human prompt carries the inbox.** `UserPromptSubmit` runs
   `msg read --ack --max-bytes 8000` on every prompt, including the owner's
   (`ledger.js`). The reply mixes the answer with worker traffic.
4. **Stop blocks after a human turn.** Up to 3 continuations of ≤ 8 KB: the
   owner sees a second chunk and cannot start a new turn until it ends.
5. **Immediate `error` wakes** from `state tick` (long-blocked reminder,
   dead-pane reap) fire from any hook write or Fleet refresh (`restore.rs`).
6. **Remote `POST /v1/sessions/:id/send`** pastes with no idle or turn gate
   (`tailnet_api.rs`).

No tmux **client** signal is read anywhere: `client_activity` (time of the
attached client's last keystroke) is the missing input.

### 1.5 Pain points with evidence

| Pain | Evidence | Status |
| ---- | -------- | ------ |
| Wake line submits the owner's draft | ADR-018 consequences; #402 open (card `402-msg-delivery-ghost-text`, in-progress since 2026-11-23) | open |
| Owner's question returns a digest of worker lines | ADR-018 §4 "a prompt always takes the whole unread inbox"; skill Turn budgets Ack vs Status | by design, now a pain |
| Turn per message on a long conversation | ADR-018 amendment 2026-12-07 context: heartbeats and `done`s were most turns; #278 | mitigated (holds) |
| Heartbeat and verify noise in the parent inbox | map #273 (verify stubs flooded the inbox; nudge spam during `verify.sh`), #274, #275, #276 open | mitigated (`report` never wakes) |
| Lost wakeups / stalled workers | ADR-018 context: worker stalled 2 h 43 min (#402 / PR #426) | fixed (hooks + waker backstop) |
| Finished sessions piled up, woken on their whole history | ADR-011 amendment 2026-12-07 (`worker reap`) | fixed |
| Silent `graph fix` 45 min with an idle parent | ADR-020 context (run 20261203T160629Z) | fixed (watchdog, `kind=error`) |
| Orchestrator pays for its whole history | ADR-009 amendment (`restart --fresh` + handoff) | fixed |
| Projection and foam disagree until a commit | ADR-021 consequences | accepted |
| Waker has no supervisor (6 h cap, reboot) | `msg.rs` shortcut; card `orch-token-leftover` item 3 | documented, deferred |
| Every status write of an agent with an `issue` re-reads every foam board; Board tab recomputes every 800 ms | `state.rs` → `live_board.rs`; `tui.rs` | latency, not tokens |

Standing preference recorded at intake 2026-11-13 (map #273): **no full
msg-transport redesign**. Any option that replaces ADR-011 §4 contradicts it.

## 2. How the big ones do it

Research ran under the ADR-019 worker boundary: `WebSearch` and most
`WebFetch` targets were denied, so primary sources were read through `gh api`
on the public docs repositories (Claude Code, GitHub Docs, Factory, mirrors of
the Codex and Cursor pages) and the few fetchable domains (kubernetes.io,
git-scm.com, docs.aws.amazon.com, learn.microsoft.com, modelcontextprotocol.io,
cloud.google.com). **V** = read today; **M** = read from a public mirror of the
official page; **U** = not fetchable here, stated from memory, verify before
quoting. Devin / Cognition and Anthropic's research-system blog are **U**.

### 2.1 Hosted coding agents

| Product | Coordination medium | Push vs pull | Conflict avoidance | Human interruption | Context / tokens | Src |
| --- | --- | --- | --- | --- | --- | --- |
| Claude Code subagents / agent teams | Parent conversation (subagents); on-disk task list with file-locked claims + per-agent JSON mailboxes (teams) | Worker pushes **one** final report; delivered "as a completion notification in a later turn"; cross-session messages are read **between tool calls**, or start a new turn when idle | No file locking for edits: "each teammate owns a different set of files"; optional worktree isolation | Permission prompts surface in the lead session; incoming messages are a **dim one-line preview** with expand; `notify_when_idle` costs no tokens in the watched session | Own context window per worker, "returns only the summary"; teams "use significantly more tokens" | V [1][2][3] |
| OpenAI Codex Cloud | Task thread + diff / PR; one workspace per task | Human pulls from the task; Slack thread gets the result back | Per-task workspace | Mobile shows "when your input is needed"; approvals can be routed to a **reviewer agent** (`auto_review`) instead of a person; PR review on `@codex review` | Not documented beyond `AGENTS.md` and per-task state | M [4] |
| Cursor Cloud Agents | Run page + PR on its own branch; "multiplayer" steering from Slack / Linear / GitHub | Human pulls; Slack notifications | Isolated VM, one branch per agent | Notifications only; no blocking ask documented | Fresh VM context; hooks (`preCompact`, `subagentStop`) | M [5] |
| GitHub Copilot cloud agent | The PR and its session log (linked from every commit) | Push = adds you as reviewer (GitHub notification); otherwise pull from the agents panel | Isolated environment, **one branch and one PR per task**; CI does not run until a human approves | No mid-task questions; steering applied "after it finishes its current tool call"; 👀 reaction + timeline event; confidence-gated approvals panel | Issue body + comments at assignment only; per-PR memory across sessions; token usage shown per session | V [6] |
| Factory Droids (subagents, Missions) | Parent's Task call; Missions: plan of features × milestones held by an orchestrator agent, Mission Control log | Subagent returns a single final message; background → `task_id`, parent notified, `TaskOutput` blocks or polls | Own session and context per subagent; remote "Droid Computer" | Subagents cannot ask (`AskUser` disabled): "reports back instead of prompting"; retry limit stops a feature instead of paging | "fresh context window, so the parent stays focused and lean"; `Summary:` / `Findings:` sections; `resume` by id | V [7] |
| Devin (Cognition) | Session per task, asks in-thread (web / Slack) | — | Independent sessions | "blocked" state, in-thread | Cognition argues for one thread + context compression over parallel subagents | U |
| Anthropic multi-agent research (blog, 2025-06) | Lead decomposes, spawns parallel subagents, gets condensed findings | — | — | — | ~15× tokens vs chat; async execution listed as future work | U |

### 2.2 Frameworks and protocols

| Framework | Medium | Push vs pull | Conflict avoidance | Human in the loop | Context | Src |
| --- | --- | --- | --- | --- | --- | --- |
| LangGraph | One typed state graph; checkpointer per `thread_id` after each super-step | Runtime drives steps (pull) | Single state object with reducers; mutation only at step boundaries | `interrupt()` pauses, `Command(resume=…)` continues; interrupted node re-runs | Subagents may keep their own history and return a result | V/U [8] |
| AutoGen / AG2 → MS Agent Framework | Actor-style runtime (`RoutedAgent`, subscriptions); group chats broadcast to all | Push (publish / subscribe) | None beyond message ordering | `Team` "doesn't provide built-in mechanisms to pause … for human input"; AG2 keeps `human_input_mode` | Microsoft warns broadcast chats grow context fast; compact between agents | V [9][10] |
| CrewAI | Crews (sequential / hierarchical manager) + Flows (events, typed state) | Flows push events; crews pull tasks in order | — | `human_input=True` blocks on console | Task `context` passes prior outputs | V/U [11] |
| Google ADK + A2A | Hierarchy + workflow agents + shared `session.state`; A2A: Agent Card, task states `submitted / working / input-required / completed …` | A2A client **polls** (`tasks/get`) or resubscribes to SSE; push notifications optional | Task id per unit of work | `input-required` is a task state, continued by a message with the same `taskId` | — | V [12][13] |
| MCP (2025-11-25 Tasks) | Host-centric; servers never see the whole conversation | Tasks are "intended for requestor polling"; status notifications "MUST NOT" be relied on | Session per server | `input_required` state | Host aggregates context | V [14] |

### 2.3 Classic patterns, one line each

| Pattern | Core idea | What it says for cdamux | Src |
| --- | --- | --- | --- |
| Blackboard (Hearsay-II 1980, Nii 1986) | Shared store + independent knowledge sources + a **control component** choosing who runs next | cdamux already has the store; the hard part is the control policy. Keep it a deterministic script (waker + hooks), not an LLM turn | U [15] |
| Queue leases / visibility timeout (SQS, beanstalkd, Celery) | Claim hides the item for a timeout; heartbeat extends; at-least-once → idempotent handlers | Agent record + live host is the lease; `reap` and the 15 min reminder are the expiry; a worker may be re-dispatched after a crash, so specs must be idempotent | V [16] |
| Actor mailboxes (Erlang / OTP, Akka, Orleans) | One mailbox per actor, sequential processing, selective receive, supervision restarts children | The inbox + cursor is a mailbox; the per-kind hold is selective receive; `restart --fresh` / `reap` are the supervisor | V/U [17] |
| Kubernetes reconcile (controllers, `status` subresource, `resourceVersion`, Leases) | Level-triggered loop toward desired state; status written only by the controller; optimistic CAS; leases with `renewTime` | Controllers are cheap, LLM turns are not: keep **state level-triggered** (files) and **wakes edge-triggered**; `agents/*.json` is the status subresource (one writer) | V [18] |
| Optimistic concurrency / CAS on refs | `git update-ref <ref> <new> <old>` updates only if unchanged; transactions all-or-nothing | A lock-free claim primitive exists in git if a cross-machine claim is ever needed; not needed today | V [19] |
| Inbox digest / batching | Gate only sensitive actions; interrupted work is faster but more stressful (Mark et al. 2008) | One digest per batch (skill rule); never a paste while the human types | V/U [10][20] |
| Git: shared board files | `merge=union` only for append-only line logs ("random order"); one file per item avoids 3-way merges; worktrees enforce one branch = one writer | ADR-016 one-card-one-file is the right call; never union-merge a structured card | V [21] |

### 2.4 What transfers to a single-owner, local-first, terminal + git setup

1. One worker, one branch, one final message. Nobody does fine-grained
   locking; file ownership is a convention plus worktrees (all products).
2. Completion arrives **between turns**, never mid-generation: Claude Code
   reads messages between tool calls, Copilot applies steering after the
   current tool call. cdamux's hook hand-over is the same shape; the paste is
   the outlier.
3. The human sees a **lightweight marker** (dim preview, 👀 reaction, reviewer
   request), never a modal and never text typed into their input.
4. Workers report, they do not ask (Factory disables `AskUser`; Copilot and
   Codex finish and request review). cdamux allows `ask` but the skill already
   pushes decisions into the spec; keep `ask` rare.
5. Status is **polled** by the party that cares (A2A, MCP Tasks, k8s); the
   expensive party (here: the LLM orchestrator) gets one coalesced signal.
6. Approval is a separate lane, never relayed by an agent (Codex reviewer
   agent, Copilot approvals panel, Claude Code auto-mode): ADR-019 already.
7. Fresh context per worker, resume by id for follow-ups: ADR-009 / ADR-011.
8. Vendors doubt parallelism pays by default (Factory open question, Claude
   Code teams cost note): keep the worker cap (ADR-015) and tiers (ADR-010).

## 3. The owner's four questions

### Q1 — Shared source instead of messages?

**Already true for state; wrong for signals.** Status, PR links, run phases
and card columns are files that readers pull (§1.1). What goes through the
inbox is a *signal that needs a turn*: an `ask` (someone must decide), an
`error` (someone must act), an `answer` / `relay` (unblock), and a coalesced
`done`. A blackboard without a wake needs a poller, and a poller here is an
LLM turn. The classic blackboard (§2) pairs the shared store with a **control
component** that decides who runs next; in cdamux that component is the
waker plus the hooks, and its weakness is timing, not medium.

Making the *git* board the bus (asks and answers in cards) would cost a
commit + push + PR per signal, race the reconcile, and reintroduce the merge
conflicts ADR-016 avoided with one file per card. Git stays the cross-machine
sync of **status**, `$CDAMUX_HOME` stays the local blackboard, the inbox stays
the signal.

**Guarantees that workers never step on each other** (present, no change):

| Risk | Guard |
| ---- | ----- |
| Two workers on one scope | one worktree + branch per worker; skill "one worker per disjoint scope"; `orch.lock` per repo |
| Two writers on one record | one writer per `agents/<id>.json`, read-modify-write under the record lock |
| Lost or torn inbox line | single `O_APPEND` write ≤ 2 KB, reader-owned cursor, partial line stays unread |
| Two merges at once | `.orch/merge.lock` flock, `--match-head-commit`, behind → refused (ADR-016) |
| Board file conflicts | one card = one file, no aggregate index (ADR-016); reconcile under a mkdir lock |
| Worker writes outside its branch | push guard: own branch only, remotes fixed (ADR-019) |
| Stale claim | `foam-board.sh claim` (git) + the live host is the lease: dormant = released, `reap` frees slots |

A **lease** in the queue sense (visibility timeout) maps onto the agent
record: `status` + a live host. The 15 min blocked reminder and `worker reap`
are the expiry. Formalising a TTL field in markdown would duplicate that.

### Q2 — Pull instead of push?

**Keep push for the signal, fix its timing; add one explicit pull.**

- A pull at every turn boundary is what the hooks already do (`Stop` and
  `UserPromptSubmit` read the inbox). The cost is that they read on the
  *human's* turns too.
- A scheduled pull (every N min) is the reconcile-loop shape. Each tick is a
  turn billed on the whole conversation. With the current holds (`done` 5 min,
  `report` 30 min) edge-triggered wakes already behave like a bounded poll with
  zero empty ticks.
- The interruption is the **paste moment**. tmux exposes `client_activity`
  (last keystroke of an attached client); the waker, `say` and `drainSay` can
  hold while it is younger than 30 s. This closes the practical side of #402
  without reading the pane.
- The **human prompt** should carry a one-line digest, not bodies. The
  orchestrator pulls (`cdamux msg read --ack`) only when the human's request
  needs it; otherwise the lines ride the next wake.

### Q3 — A work board per orchestrator?

**It exists as a projection; do not make it a written artefact.** `GET
/v1/board?scope=orch:<id>` and the Fleet Board tab already show the cards an
orchestrator's workers hold, with live `blocked` / `working` overlay
(ADR-021). Non-card work (reviewers, research, live ops) is in
`agents/*.json` with `parent` = the orchestrator; ADR-021 chose no synthetic
cards for those in its first pass.

What is missing is a **one-call text read** for the orchestrator itself:
live workers with status, age, last message kind, PR state; unread counts;
due asks. That is `cdamux digest` (≤ 1 KB), computed from the same records
the projection uses. It replaces `worker ls` + `board refresh` in Status
turns and feeds the prompt digest line. A markdown board written by the
orchestrator would be a second writer per card and git churn per status
change: rejected in ADR-021 and again here.

### Q4 — Context and tokens without losing information quality

| Lever | Exists | Gap |
| ----- | ------ | --- |
| Summaries not dumps | `--ref`, ≤ 2 KB lines, skill "read 30 lines of a ref", one digest per batch | human prompt still takes bodies |
| Fewer turns | holds per kind (ADR-018), `reap`, no `report` journal | wake timing collides with the human |
| Bounded conversation | `restart --fresh` + handoff ≤ 64 KB (ADR-009) | handoff is hand-written; fine |
| Cheap worker start | spec + 1.5 KB preamble, no chat inheritance | session-start hook blocks (KISS, routing, repo map) are several KB per worker; measure before trimming |
| Right party, fast | `ask` / `error` wake at once; `msg answer` lets the human answer a worker directly; Neomind feed | an `ask` waits while the owner types (bounded; reminder at 15 min) |
| Live picture in one read | projection, `worker ls`, `board refresh` | three calls; `digest` makes it one |

Nothing above loses information: bodies stay in the inbox until acked, the
journal keeps asks, errors and replies, and the digest names every due ask.

## 4. Options

| | A — v1 + targeted fixes | B — v1.5 hybrid | C — v2 blackboard + reconcile |
| - | - | - | - |
| What | presence-aware wake; digest line on human prompts; Stop hand-over after a human turn only for ask/error; `cdamux digest` | A, plus `done` / `report` become agent-record fields (`result`, `pr`, `checks`), no inbox line; messages only for ask / error / answer / relay | board (foam + `$CDAMUX_HOME`) is the medium for every signal; cdamuxd watches files, computes desired vs observed, wakes the orchestrator with a plan; orchestrator pulls on a schedule |
| Cost | **S** per slice (3 slices; ~1 day each with tests) | **M** (A + orch.sh parent messaging, preamble, skill, events consumers; ~1 week) | **L** (daemon required, hooks, orch.sh, Neomind feed, restore, tests; several weeks) |
| Risk | low: `wake_plan` truth table and `delivery_tmux` cover it | medium: a project orchestrator's "one `done` per batch" contract and the Neomind `status: done` signal change shape | high: big-bang; a daemon becomes mandatory (ADR-004 keeps it optional); scheduled pulls burn turns with nothing to do |
| What breaks | tests and skill text only | `orch_cdamux_parent_msg_worker`, worker preamble, `cda-orchestrator` Events table, feed readers that expect `msg` for a project orchestrator's `done` | ADR-004, ADR-011 §4, ADR-018, ADR-021 "do not write foam from cdamux", standing preference #273 |
| Migration | additive config and hook fields; old binary = old behaviour | flag on `msg send --kind done` to write state instead of a line; two releases of dual read | new ADR replacing ADR-011 §4 and ADR-018; parallel run; cutover |
| Owner Q1 | state pulled, signals pushed (as today) | same, fewer kinds pushed | everything pulled |
| Owner Q2 | push timed by presence; explicit pull available | same | scheduled pull |
| Owner Q3 | projection + `digest` | same | board is the SoT for work too |
| Owner Q4 | fewer bodies on human turns; one cheap read | marginal: one coalesced ≤ 2 KB line saved | worse: empty ticks are billed turns |
| "Don't step on each other" | unchanged guarantees (§3 Q1) | unchanged | needs claims / leases on cards in git plus conflict handling: new surface |

**B's marginal value is low**: the `done` line is already coalesced and ≤ 2 KB,
and `digest` gives the live PR state at wake time regardless. Keep B as a
follow-up only if measurements after A still show `done` turns as a cost.

## 5. Recommendation

**Option A, in this order. Each slice ships alone, docs-first per ADR-023.**

### Slice 1 — presence-aware paste (S)

- `wake_plan` gains `presence_age` from `tmux list-clients -t <session> -F
  '#{client_activity}'` (newest client). Younger than
  `wake_presence_secs` (default 30, `[orchestrator]` + env) → `After(presence)`.
- Same check in `say` (immediate paste) and `drainSay`.
- Acceptance: `wake_plan` truth table rows for presence; `delivery_tmux` test
  with a fake attached client sending keys → no paste until 30 s after the
  last key; a session with no client behaves as today; `docs/architecture.md`
  and ADR-018 cross-reference.

### Slice 2 — human turns stay human (S)

- `status.js` records `turn_kind` (`wake` when the prompt is `📨 N`, `say`
  when it starts with `[<label>]` from the say queue, else `human`).
- `UserPromptSubmit`: bodies only for `wake`; else one digest line
  (`cdamux msg due --digest` or the slice-3 command), ack nothing.
- `Stop`: for `human` / `say` turns hand over only due `ask` / `error`;
  `done` / `report` stay for the waker. `wake` turns unchanged.
- Acceptance: `hooks/test.sh` cases (human prompt with unread `done` → digest
  line only, inbox unacked; human prompt with due `ask` → bodies of the ask at
  Stop; wake prompt → bodies as today); skill `cda-orchestrator` Delivery
  section updated; ADR-018 §4 amended by ADR-023.

### Slice 3 — `cdamux digest` (S/M)

- One read ≤ 1 KB: per live worker of the caller `name · status (age) · last
  msg kind (age) · PR #n state`; unread counts by kind; due asks with ids.
  Reads `agents/`, `inbox/`, the cached `pr` field when present; writes
  nothing.
- Used by slice 2's digest line and by the skill's Status turn (replaces
  `worker ls` + `board refresh` there; dispatch turns keep `board refresh`).
- Acceptance: golden-output test on a fixture home; size cap test; skill
  Turn budgets table updated.

### What NOT to build

- A cdamuxd reconcile loop or any scheduled orchestrator pull.
- A markdown work board per orchestrator, or any cdamux write into foam
  (ADR-021).
- Asks / answers through git (board as bus); CRDT or union-merge tricks on
  board files (one file per card already avoids the conflict).
- `done` as state only (Option B) until measured after A.
- Draft detection in the pane capture (#402's original approach); presence
  replaces it for the orchestrator pane. #402 stays open only for worker
  panes, where no human types.
- Fleet unread glyphs, native wake upgrades, `worker spawn --ephemeral`, acks
  with no model turn: other cards, unchanged.

### Interactions with the Fleet UI simplification (PR #489, card `fleet-ui-simplify`)

- No code overlap: ADR-023 touches `msg.rs`, `say.rs`, hooks and the CLI;
  #489 touches `tui.rs`, `app_tabs.rs`, `keymap.rs`, settings.
- The Board side tab (kept by #489) with scope `orch:<id>` remains the visual
  per-orchestrator work view; `digest` is its text twin for the model. No new
  tab is proposed (ADR-021 §7 holds).
- ADR numbering: #489 proposes ADR-022, hence ADR-023 here. If #489 is
  dropped, renumber; do not reuse 022 while it is open.
- A later "inbox" line in Fleet's agent row (unread counts from `digest`)
  would fit #489's merged tab-row layout; out of scope for both.

## Sources

Repo: ADR-004, 009, 010, 011, 016, 018, 019, 020, 021; cards `278-orch-token-
workflow`, `orch-token-leftover`, `402-msg-delivery-ghost-text`,
`444-wake-live-cursor-after-done`, `482-cdamux-live-board`; issues #273, #274,
#275, #276, #278, #402, #479; `cdamux/docs/{architecture,events,say}.md`;
`cdamux/crates/cdamux-core/src/{msg,tmux,say,restore,live_board,state}.rs`;
`cdamux/hooks/{status,ledger}.js`; `skills/core/cda-dev/scripts/lib/{cdamux_state,graph}.sh`;
`skills/core/cda-orchestrator/SKILL.md`; PR #489.

Web (V = read 2026-12-07; M = official page read from a public mirror; U = not
fetchable under the worker boundary, verify before quoting):

1. V Claude Code subagents — <https://code.claude.com/docs/en/sub-agents>
2. V Claude Code agent teams — <https://code.claude.com/docs/en/agent-teams>
3. V Claude Code cross-session messaging — <https://code.claude.com/docs/en/cross-session-messaging>
4. M OpenAI Codex cloud, environments, Slack, GitHub, auto-review, mobile —
   <https://learn.chatgpt.com/docs/cloud> and siblings (mirror
   `ThomasRizzo/codex-cli-docs-offline`, 2026-11-16)
5. M Cursor Cloud Agents — <https://cursor.com/docs/cloud-agent> (mirrors
   `mrkhachaturov/agent-harness-docs` 2026-12-07, `AGK-repo/Cusrsor_Docs` 2026-11-06)
6. V GitHub Copilot cloud agent — `github/docs` `main`:
   `content/copilot/how-tos/use-copilot-agents/cloud-agent/use-cloud-agent-on-github.md`,
   `…/manage-and-track-agents.md`, `…/about-cloud-sandboxes.md`,
   `…/manage-rationale-confidence-approvals.md`
7. V Factory Droids — `Factory-AI/factory` `docs/cli/configuration/custom-droids.mdx`,
   `docs/features/missions/{overview,planning,troubleshooting,reference}.mdx` (2026-11-20)
8. V AWS prescriptive guidance, LangGraph —
   <https://docs.aws.amazon.com/prescriptive-guidance/latest/agentic-ai-frameworks/langchain-langgraph.html>;
   U LangGraph interrupts / multi-agent — <https://docs.langchain.com/oss/python/langgraph/interrupts>,
   <https://docs.langchain.com/oss/python/langgraph/multi-agent>
9. V Microsoft Agent Framework, migration from AutoGen (2026-10-26) —
   <https://learn.microsoft.com/en-us/agent-framework/migration-guide/from-autogen/>
10. V Azure AI agent design patterns (2026-12-04) —
    <https://learn.microsoft.com/en-us/azure/architecture/ai-ml/guide/ai-agent-design-patterns>
11. V AWS prescriptive guidance, CrewAI —
    <https://docs.aws.amazon.com/prescriptive-guidance/latest/agentic-ai-frameworks/crewai.html>;
    U <https://docs.crewai.com/en/concepts/flows>, <https://docs.crewai.com/en/concepts/tasks>
12. V Google Cloud blog, ADK (2025-04-09) and A2A upgrade (2025-08-01) —
    <https://cloud.google.com/blog/products/ai-machine-learning/build-and-manage-multi-system-agents-with-vertex-ai>,
    <https://cloud.google.com/blog/products/ai-machine-learning/agent2agent-protocol-is-getting-an-upgrade>
13. V A2A task lifecycle as implemented by Microsoft (2026-12-01) —
    <https://learn.microsoft.com/en-us/agent-framework/integrations/by-component/agent-services/a2a>;
    V A2A contract on Bedrock AgentCore —
    <https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/runtime-a2a-protocol-contract.html>
14. V MCP architecture (2025-06-18) and Tasks (2025-11-25) —
    <https://modelcontextprotocol.io/specification/2025-06-18/architecture>,
    <https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/tasks>
15. U Erman et al., "The Hearsay-II Speech-Understanding System", ACM Computing
    Surveys 12(2), 1980 — <https://dl.acm.org/doi/10.1145/356810.356816>;
    Nii, "Blackboard Systems", AI Magazine 7(2), 1986 — <https://doi.org/10.1609/aimag.v7i2.537>
16. V SQS visibility timeout and standard queues —
    <https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-visibility-timeout.html>,
    <https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/standard-queues.html>
17. V Orleans overview (2026-06-29) — <https://learn.microsoft.com/en-us/dotnet/orleans/overview>;
    U Erlang processes / OTP supervisors — <https://www.erlang.org/doc/system/ref_man_processes.html>,
    <https://www.erlang.org/doc/system/sup_princ.html>
18. V Kubernetes controllers, objects, API concepts, CRD status subresource, Leases,
    coordinated leader election — <https://kubernetes.io/docs/concepts/architecture/controller/>,
    <https://kubernetes.io/docs/reference/using-api/api-concepts/>,
    <https://kubernetes.io/docs/tasks/extend-kubernetes/custom-resources/custom-resource-definitions/>,
    <https://kubernetes.io/docs/concepts/architecture/leases/>
19. V `git update-ref` — <https://git-scm.com/docs/git-update-ref>
20. U Mark, Gudith, Klocke, "The Cost of Interrupted Work: More Speed and Stress",
    CHI 2008 — <https://dl.acm.org/doi/10.1145/1357054.1357072>
21. V gitattributes `merge=union`, `git notes`, `git worktree` —
    <https://git-scm.com/docs/gitattributes>, <https://git-scm.com/docs/git-notes>,
    <https://git-scm.com/docs/git-worktree>
