# Orchestration v2 study — shared board, pull vs push, context budget

#architecture #cdamux #research #cost

Owner question (2026-12-07): is a v2 redesign of the orchestration system
(cdamux core + `orch.sh` + msg / wake) more relevant than incremental fixes to
v1? Decision card: [[../board/orch-v2-decision|orch-v2-decision]]. ADR draft:
[[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] (accepted
2026-12-07; cards `orch-presence-wake`, `orch-human-turn-digest`,
`orch-cdamux-digest`, `orch-inbox-sender-bound`, `worker-stuck-detector`).
Study only; no code changed.

## TL;DR

1. **No v2.** The blackboard already exists (`$CDAMUX_HOME` agents / runs / inbox, foam cards, `GET /v1/board`); readers already **pull** state. Messages carry only what needs a turn.
2. The pain is **when a wake is typed**: the waker watches pane *output*, never human *input*, and the owner's own prompt drags the whole inbox along.
3. A scheduled pull (reconcile loop) costs more here: each orchestrator turn is billed on its whole conversation, so an empty tick is the worst case.
4. Keep edge-triggered wakes, make them **presence-aware** (tmux `client_activity`), keep human turns human (digest line, not bodies), add one cheap read (`cdamux digest`).
5. "Don't step on each other" is already guaranteed: worktree per worker, one writer per record, O_APPEND inboxes, per-repo flocks, one card = one file, push guard. A board-as-bus would add git conflicts.
6. Recommendation: **Option A**, three S slices, each shippable alone (ADR-023). Not B (`done` as state: marginal), not C (daemon + rewrite of ADR-011 §4 / ADR-018).
7. Do not build: a cdamuxd reconcile loop, scheduled polling turns, a markdown work board per orchestrator, asks through git, draft detection in the pane.
8. **Failure pass (2026-12-07, web verified).** Every external claim is now read from its primary source (§ Sources: no U left; three corrected). Option A repeats **no documented failure**: it is the shape the vendors converged on after their failures (deliver at a breakpoint, push only what blocks, poll state cheaply). The documented failures that *could* reach us are listed in § 6 with the guard each slice carries: lost-before-delivered lines (Claude Code #25383), turn-boundary delays that hide a final report (#76500), bodies injected twice (#76021), duplicate workers spawned from memory after compaction (#55586), typed Enter landing in a draft (#402, DEV write-up), Stop-hook loops (hooks docs), notification fatigue (SRE, CHI). Two guards are outside the three slices and become decision line 6: a per-sender inbox cap and a worker stuck detector.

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

First pass (PR #490) ran under the ADR-019 worker boundary without web access:
primary sources came through `gh api` mirrors and a few fetchable domains, and
Devin / Cognition, Anthropic's research-system post and the classic papers were
stated from memory (**U**). Second pass (2026-12-07, `--web`): every source was
read from its primary page; **V** = verified today, **M** = official page read
from a public mirror, **C** = corrected (the first pass was wrong or imprecise;
the correction is in the row). No **U** remains. Three corrections of note:
Anthropic's post does not say "agents continued running after one failure" (it
says "errors compound"); CrewAI's `human_input` is a final-answer review, not an
arbitrary mid-task ask; "one writer per status" in Kubernetes is a kubebuilder
convention, not an API rule. Redirects seen today: `cursor.com/docs` →
`docs.grok.com/build`, `developers.openai.com/codex` → `learn.chatgpt.com/docs`,
`docs.factory.ai` → `docs.factory.com`, `cognition.ai` → `cognition.com`.

### 2.1 Hosted coding agents

| Product | Coordination medium | Push vs pull | Conflict avoidance | Human interruption | Context / tokens | Src |
| --- | --- | --- | --- | --- | --- | --- |
| Claude Code subagents / agent teams | Parent conversation (subagents); on-disk task list with file-locked claims + per-agent JSON mailboxes (teams) | Worker pushes **one** final report; delivered "as a completion notification in a later turn"; cross-session messages are read **between tool calls**, or start a new turn when idle | No file locking for edits: "each teammate owns a different set of files"; optional worktree isolation | Permission prompts surface in the lead session; incoming messages are a **dim one-line preview** with expand; `notify_when_idle` costs no tokens in the watched session | Own context window per worker, "returns only the summary"; teams "use significantly more tokens" | V [1][2][3] |
| OpenAI Codex Cloud | Task thread + diff / PR; one workspace per task | Human pulls from the task; Slack thread gets the result back | Per-task workspace | Launch (2025-05) "lacks … the ability to course-correct the agent while it's working"; steering and async questions came in 2025–26; Slack approvals are "a private approval card with Allow and Deny"; review flags "only P0 and P1 issues" | Not documented beyond `AGENTS.md` and per-task state | V [4] |
| Cursor Cloud Agents | Run page + PR on its own branch; steering from Slack / Linear / GitHub | Human pulls; since 2026-08 "no longer push a turn-finished notification"; push only "when an agent asks a question or needs your approval" | Isolated VM, one branch per agent; PR opened for every run (2026-11) | No blocking ask documented | Legacy plans "always run in Max Mode"; per-session cost warnings "on our radar" (2026-03) | V [5] |
| GitHub Copilot cloud agent | The PR and its session log (linked from every commit) | Push = adds you as reviewer (GitHub notification); otherwise pull from the agents panel | Isolated environment, "one branch at a time and can open one pull request per task"; CI does not run until a human approves; 59 min hard cap per Actions session | No mid-task questions; steering "adapt[s] as soon as its current tool call completes"; cannot approve or merge | Issue body + comments at assignment; "exactly one Copilot premium request per session" (2025-07) | V [6] |
| Factory Droids (subagents, Missions) | Parent's Task call; Missions: plan of features × milestones held by an orchestrator agent, Mission Control log | Subagent returns a single final message; background → `task_id`, parent notified, `TaskOutput` blocks or polls | Own session and context per subagent; remote "Droid Computer" | "The `AskUser` tool is disabled for a subagent"; "reports back instead of prompting"; retry limit warns instead of paging | "fresh context window, so the parent stays focused and lean"; `Summary:` / `Findings:` sections; `resume` by id | V [7] |
| Devin (Cognition) | Session per task, asks in-thread (web / Slack); managed Devins: coordinator session scopes, monitors, "resolves conflicts, and compiles results" | Push: `StatusEvent` with `userActionRequired` ("Answer 2 decisions"); session sleeps after 5 min idle, any message wakes it | One cloud IDE per Devin (2.0, 2025-04) | SDK status `blocked` (v3 REST: `running` + `waiting_for_user`); confidence 🟢🟡🔴 with clarifying questions (2.1, 2025-05) | Cognition 2025-06: single thread + compressor; 2026-04: multi-agent works when "writes stay single-threaded" | V [22][23][24] |
| Anthropic multi-agent research (blog, 2025-06-13) | Lead decomposes, spawns parallel subagents, gets condensed findings | Lead "execute[s] subagents synchronously"; "Asynchronous execution would enable additional parallelism" | Each subagent gets "an objective, an output format … and clear task boundaries" | — | "about 15× more tokens than chats"; early agents "spawning 50 subagents for simple queries", "distracting each other with excessive updates" | V [25] |

### 2.2 Frameworks and protocols

| Framework | Medium | Push vs pull | Conflict avoidance | Human in the loop | Context | Src |
| --- | --- | --- | --- | --- | --- | --- |
| LangGraph | One typed state graph; checkpointer per `thread_id` after each super-step | Runtime drives steps (pull) | Single state object with reducers; mutation only at step boundaries | `interrupt()` pauses, `Command(resume=…)` continues; "the runtime restarts the entire node from the beginning", so side effects before the interrupt re-run | Subagents may keep their own history and return a result; `recursion_limit` → `GraphRecursionError` | V [8] |
| AutoGen / AG2 → MS Agent Framework | Actor-style runtime (`RoutedAgent`, subscriptions); group chats broadcast to all | Push (publish / subscribe) | None beyond message ordering | `Team` "doesn't provide built-in mechanisms to pause … for human input"; AG2 keeps `human_input_mode` | Microsoft warns broadcast chats grow context fast; AutoGen archived 2026-11-20, successor is a typed graph with checkpointing | V [9][10] |
| CrewAI | Crews (sequential / hierarchical manager) + Flows (events, typed state) | Flows push events; crews pull tasks in order | — | C: `human_input=True` is a review of the *final answer* ("the agent prompts the user for input before delivering its final answer"); console blocking is the implementation, not the contract | Task `context` passes prior outputs | V [11] |
| Google ADK + A2A | Hierarchy + workflow agents + shared `session.state`; A2A: Agent Card, task states `submitted / working / input-required / completed …` | A2A client **polls** (`tasks/get`) or resubscribes to SSE; push notifications optional; users asked for long-poll because "it feels incongruous to perform a blocking send, but then have to do non-blocking polling" (#1381) | Task id per unit of work | `input-required` "is an interrupted state"; one answer per input request (#2568) | — | V [12][13][26] |
| MCP (2025-11-25 Tasks) | Host-centric; servers never see the whole conversation | Tasks are "intended for requestor polling"; status notifications "MUST NOT" be relied on | Session per server | `input_required` state | Host aggregates context | V [14] |

### 2.3 Classic patterns, one line each

| Pattern | Core idea | What it says for cdamux | Src |
| --- | --- | --- | --- |
| Blackboard (Hearsay-II 1980, Nii 1986) | Shared store + independent knowledge sources + a **control component** that "allocates limited processing resources first to the most promising incremental actions" | cdamux already has the store; the hard part is the control policy. Keep it a deterministic script (waker + hooks), not an LLM turn. The serial control loop was the documented bottleneck (IJCAI-91) | V [15] |
| Queue leases / visibility timeout (SQS, beanstalkd, Celery) | Claim hides the item for a timeout; heartbeat extends; at-least-once: "more than one copy of a message might be delivered", even within the timeout | Agent record + live host is the lease; `reap` and the 15 min reminder are the expiry; a worker may be re-dispatched after a crash, so specs must be idempotent | V [16] |
| Actor mailboxes (Erlang / OTP, Akka, Orleans) | One mailbox per actor, sequential processing, selective receive, supervision restarts children | The inbox + cursor is a mailbox; the per-kind hold is selective receive; `restart --fresh` / `reap` are the supervisor. Erlang's documented failure: selective receive on a long queue "is very expensive"; mailboxes are unbounded by default | V [17] |
| Kubernetes reconcile (controllers, `status` subresource, `resourceVersion`, Leases) | Level-triggered loop toward desired state; spec / status split; optimistic CAS; leases with `renewTime`. C: one writer per status is a kubebuilder convention, not an API rule | Controllers are cheap, LLM turns are not: keep **state level-triggered** (files) and **wakes edge-triggered**; `agents/*.json` is the status subresource (one writer, ADR-011) | V [18] |
| Optimistic concurrency / CAS on refs | `git update-ref <ref> <new> <old>` updates only if unchanged; transactions all-or-nothing | A lock-free claim primitive exists in git if a cross-machine claim is ever needed; not needed today | V [19] |
| Inbox digest / batching | Interrupted work is finished "in less time with no difference in quality" but with "more stress, higher frustration, time pressure and effort" (Mark 2008); "scheduling notifications at breakpoints reduces frustration and reaction time relative to delivering them immediately" (Iqbal & Bailey 2008); "Every page should be actionable" (SRE) | One digest per batch (skill rule); never a paste while the human types; `ask` / `error` stay the urgent lane | V [10][20][27] |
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
   pushes decisions into the spec; keep `ask` rare. Do not remove it: "fail to
   ask for clarification" is a measured failure mode (MAST, 6.8 % of failures)
   and Devin added clarifying questions in 2.1 after a month-long review found
   it "never suggested … the problem was somewhere else" (§ 6, F13).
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
| Documented failure it repeats (§6) | none: the shape vendors converged on (Cursor 2026-08 push policy, Claude Code dim preview, defer-to-breakpoint); residual F2 / F3 get tests | state shape drift across four readers during migration (F14); status lag blocking dependents (Claude Code task list) | hot loop with billed ticks (k8s, MCP Tasks, A2A #1381), serial control bottleneck (blackboard, IJCAI-91), unbounded runs (AutoGen, Swarm) |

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
  and ADR-018 cross-reference. Guards (§ 6.3): F5 (the test above); F2: with
  continuous keystrokes a due `ask` is never pasted, and once keystrokes stop
  the wake fires within presence + quiet, never later.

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
  section updated; ADR-018 §4 amended by ADR-023. Guards (§ 6.3): F1 (digest
  leaves the cursor unchanged); F3 (digest then wake → each body once, cursor
  advanced once); F6 (human turn with only held `done` / `report` → Stop lets
  the turn end, `handover_held` logged); F7 / F13 (digest names due ask ids;
  `ask` / `error` are never held by this slice).

### Slice 3 — `cdamux digest` (S/M)

- One read ≤ 1 KB: per live worker of the caller `name · status (age) · last
  msg kind (age) · PR #n state`; unread counts by kind; due asks with ids.
  Reads `agents/`, `inbox/`, the cached `pr` field when present; writes
  nothing.
- Used by slice 2's digest line and by the skill's Status turn (replaces
  `worker ls` + `board refresh` there; dispatch turns keep `board refresh`).
- Acceptance: golden-output test on a fixture home; size cap test; skill
  Turn budgets table updated. Guards (§ 6.3): F4 (fixture with a live, a
  dormant and a reaped worker → the first two listed with age and liveness;
  skill rule "spawn only after `digest`"); F10 (≤ 1 KB cap test).

### Outside the slices — decision line 6

Two guards the failure pass found missing are independent of A and small;
they become backlog cards if the owner takes line 6 of the decision card:

- **6a — per-sender inbox bound** (F8): drop identical consecutive lines from
  one sender, cap unacked lines per sender, `msg send` reports `refused`.
  Mirrors Claude Code's "rate-limits repeated messages per sender, drops
  identical repeats … and queues at most 50 accepted messages".
- **6b — worker stuck detector** (F9): N identical tool calls or an unchanged
  pane tail over M minutes → one `error` line to the parent; thresholds in
  `[orchestrator]` config, because OpenHands had to make theirs configurable
  after false positives (#762).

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

## 6. Failure analysis — what failed elsewhere, why, and the guard here

Owner ask (2026-12-07): "I want to be sure we pick the right method, and that
what we do was not already a failure elsewhere. If it failed, we must know why
and how to guard against it." Method: for each pattern (A, B, C) and each
close analogue, documented failures, abandonments, rewrites and known
limitations were read from primary sources (vendor docs and changelogs, issues
in the official repos, papers). Each row below names the failure, its root
cause as the source states it, where it would bite cdamux, and the guard —
existing (ADR) or carried by a slice with an acceptance criterion. Issue
numbers without a repo are `anthropics/claude-code`; sources are [22]–[33].

### 6.1 Per pattern

**A — push signals, presence-aware delivery, digests (recommended).** Closest
analogues: Claude Code agent-team mailboxes and idle notifications, Cursor's
2026-08 push policy, Devin's `StatusEvent`, Slack / Teams DND and Apple Focus,
the HCI defer-to-breakpoint line. What failed in those: lines marked read
before delivery (F1), final reports lost at turn boundaries (F2), the same
notification injected twice (F3), typed Enter landing in a draft (F5), stop
hooks that never let a turn end (F6), notification volume that users tune out
(F7). None of them is caused by the push-plus-digest shape; each is a
delivery-mechanics bug with a known guard, and A's three slices carry those
guards explicitly (§ 6.3). The vendors ended where A starts: Cursor "no longer
push[es] a turn-finished notification" and pushes only "when an agent asks a
question or needs your approval" (2026-08-31); Claude Code shows incoming
messages as a dim one-line preview; Iqbal & Bailey measured that deferring to a
breakpoint "reduces frustration and reaction time". A repeats no documented
failure. Its two residual risks are the ones A itself introduces: a presence
hold that delays an `ask` (F2) and a second injection path, the digest line,
next to the wake bodies (F3). Both get an acceptance test.

**B — board-as-state hybrid.** Analogues: Claude Code's shared task list
("Task status can lag: teammates sometimes fail to mark tasks as completed,
which blocks dependent tasks"; claims need file locking), Kubernetes controller
fights when two writers assert one field (F11), and state shape drift when the
same fact has two encodings (Devin's SDK `blocked` vs REST `running` +
`waiting_for_user`; Claude Code idle notifications that "sometimes" carry the
reply, #60199) (F14). B turns a worker's `done` into record fields read by the
orchestrator, `orch.sh`, the Neomind feed and Fleet: one fact, four readers,
two encodings during migration. Not a failure if one writer per record holds
(ADR-011) and the dual-read window is explicit, but the gain is one coalesced
≤ 2 KB line (§ 4). Stays a follow-up after measurement.

**C — blackboard + reconcile loop + orchestrator pull.** Analogues: the
blackboard control loop as a serial bottleneck ("we avoided the control
bottleneck observed by Rice et al.", IJCAI-91), Kubernetes hot loops and resync
herds (guards: exponential backoff 5 ms → 1000 s, 10 h resync with 10 % jitter
"so that all controllers will not send list requests simultaneously"), MCP
Tasks ("Requestors MUST NOT rely on receiving this notifications" and a
`pollInterval` to honour), A2A users asking for long-poll because polling after
a blocking send "feels incongruous" (#1381), and unbounded agent loops
(AutoGen "a run can go on forever", Swarm `max_turns = inf`). In every one of
these the poller is cheap code; in C the poller is an LLM turn billed on the
whole conversation (§ 1.3) plus a daemon ADR-004 keeps optional. C repeats the
hot-loop failure by construction, with the tick priced in tokens. Rejected,
unchanged.

### 6.2 Analogues not tied to one pattern

| Analogue | What failed (source) | Root cause | Guard here |
| -------- | -------------------- | ---------- | ---------- |
| MAST taxonomy, 7 systems, 1 642 traces [28] | Failure rates "41% to 86.7%"; top modes: step repetition 15.7 %, reasoning-action mismatch 13.2 %, unaware of termination 12.4 %, disobey task spec 11.8 %, incorrect verification 9.1 %, fail to ask for clarification 6.8 % | Prompt-level fixes gave small gains; "topology-based changes are more effective than prompt-based changes" (a verifier with final say) | Topology already: spec file with acceptance, independent review + verify before merge (ADR-016), `ask` lane, `done` once. Gap: step repetition inside a worker is not detected (F9) |
| Cognition 2025-06 → 2026-04 [22][23] | Parallel subagents produced "a background that looks like Super Mario Bros."; "parallel-writer swarms" still "don't see meaningful adoption"; "Agents assume they share state with their children when they don't" | "Actions carry implicit decisions, and conflicting decisions carry bad results"; context not shared | One worker per disjoint scope and branch, spec self-contained (skill), no shared working tree. What works per Cognition, manager–child delegation with single-threaded writes, is cdamux's shape |
| Anthropic research system [25] | "spawning 50 subagents for simple queries", agents "distracting each other with excessive updates", "performed the exact same searches", "Agents are stateful and errors compound" | Vague delegation; synchronous lead; no checkpoints | `max_workers` (ADR-015), tiers (ADR-010), `report` never wakes (ADR-018), durable records + `restart --fresh` handoff (ADR-009) |
| Claude Code agent teams [29] | "approximately 7x more tokens" in plan mode; "/resume … do not restore in-process teammates"; "Sometimes the lead starts implementing tasks itself"; "The lead can stop early" | Team membership lives in the conversation; cost per message is a full-context turn | Membership lives in `agents/*.json`; `digest` reads it (slice 3); holds cut turns (ADR-018) |
| Devin [24][30] | Answer.AI month: 3 / 20 successes, "spend days pursuing impossible solutions", "never suggested … the problem was somewhere else" | "initial prompts are underspecified"; no feasibility check or escalation | Cognition's guards (planner, confidence score with clarifying questions, task sizing XS–M) map to: spec with acceptance, `ask` immediate, tiers. Keep `ask` (F13) |
| AutoGen → archived 2026-11-20 [31] | Infinite loops on exact-match termination; "gratitude loop"; SelectorGroupChat livelock (#7471); "a hanging LLM call blocked an entire pipeline for 5 minutes" (#7265) | No structural termination; blocking calls without timeout; broadcast context growth | Per-kind holds, 3 Stop blocks, 6 h waker cap, 15 min reminder, `reap`. Gap: no per-sender cap (F8) |
| OpenAI Swarm → Agents SDK [31] | Swarm "replaced"; `max_turns` default `inf` | Unbounded loop | `MaxTurnsExceeded`-style bound exists for Stop blocks only; worker turns are bounded by the spec and the human merge gate |
| OpenHands / SWE-agent [32] | Edit loops are 23.4 % of SWE-agent failures; OpenHands StuckDetector halts on "the same action produces the same observation repeatedly (4+ times)", then needed configurable thresholds after false positives on an intentional 5 min poll (#762) | Repetition invisible to the agent; fixed thresholds misfire | Not present for workers (F9): a backlog card, thresholds configurable from day one |
| LangGraph / CrewAI HITL [8][11] | "the runtime restarts the entire node from the beginning" on resume (side effects repeat); CrewAI in-memory await "broke on every timeout in the stack" | Waiting in process memory instead of durable state | An `ask` is a durable inbox line plus sticky `blocked` on the record; survives `restart --fresh` (F12) |
| A2A / MCP Tasks [26] | Push-notification config leaks secrets, no delivery id, no retry semantics (#1988); two answers to one `input-required` both run (#2568) | Notifications as transport; no single-answer rule | Inbox is local and acknowledged by the reader's cursor, no webhook; second `answer` to a lifted ask rides as a line, not a second run |
| Terminal-typed wakes [33] | "the Enter that came with it will submit whatever the box holds"; "pressing Enter blindly into the wrong pane can accept a y/N default"; send-keys before the shell is ready (#40168) | Keystrokes are unacknowledged and blind to human input | ADR-018 (no body typed, `turn` gate), ADR-019 (no Enter on a dialog), slice 1 presence (F5) |
| Alerting and interruption research [27] | "employees second-guess, skim, or even ignore incoming alerts"; drug alerts "overridden by clinicians in 49% to 96% of cases"; no notifications at all → "anxious" (Pielot 2017); batching 3×/day beat hourly (Fitz 2019) | Volume without actionability; or silence without an urgent lane | Holds for `done` / `report`, immediate `ask` / `error`, digest line (F7) |

### 6.3 Known failure modes and guards

| # | Failure (source) | Root cause | Where it bites cdamux | Guard | Carried by | Acceptance |
| - | ---------------- | ---------- | --------------------- | ----- | ---------- | ---------- |
| F1 | Line marked read before delivery, never retried: teammate "permanently frozen" (#25383) | Ack decoupled from delivery, no retry | Any hook that reads the inbox | Ack only what the hook returns (ADR-018 §3); waker backstop re-polls | ADR-018; slice 2 | `hooks/test.sh`: human prompt with unread lines → digest line only, cursor unchanged |
| F2 | Delivery only at turn boundaries: 5–62 min delays, final report "never arrives" (#76500, #86090) | "Final text" is not a message; poller stops with the last teammate | A presence hold delays a due `ask` | `done` is an explicit line; hold pauses only the *typed* wake; the next human prompt carries a digest naming due asks; 15 min reminder (`error`) still fires | slice 1 + 2 | `delivery_tmux`: continuous keystrokes → no paste; keystrokes stop → wake within presence + quiet; a due ask appears in the digest line of the next human prompt |
| F3 | Same notification injected twice; 34 of 39 user messages were notifications (#76021) | Two injection paths for one event | Digest line (human prompt) + bodies (wake) are two paths | Digest acks nothing and prints counts, never bodies; bodies ride one wake | slice 2 | `hooks/test.sh`: digest then wake → each body once in the transcript, cursor advanced once |
| F4 | Lead re-spawns teammates it believes missing: 10–151 duplicates after compaction (#55586); idle vs dead indistinguishable (#29271); "spawning 50 subagents" (Anthropic) | Membership in conversation memory; no liveness; vague delegation | An orchestrator after `restart --fresh` or a long session | Records are the membership; `digest` lists live workers with liveness and age; `max_workers` (ADR-015) | slice 3; skill | Golden fixture with live, dormant, reaped workers → the first two listed with age; skill: spawn only after `digest` |
| F5 | Typed Enter submits a draft or accepts a dialog default (#402; DEV write-up; Codeman) | Keystrokes blind to human input | Orchestrator pane with a human attached | `turn` gate + no body typed (ADR-018), no Enter on dialogs (ADR-019), presence hold on `client_activity` | slice 1 | `delivery_tmux` with a fake attached client sending keys → no paste until 30 s after the last key; no client → today's rule |
| F6 | Stop hook blocks on a condition that never resolves (hooks docs: `stop_hook_active`, 8-cap; FileChanged example "loops forever") | Hook re-fires on its own effect | Slice 2 changes the Stop hand-over | `MAX_STOP_BLOCKS = 3`, `handover_held` when nothing is due | slice 2 | `hooks/test.sh`: human turn with only held `done` / `report` → no block, `handover_held` logged; wake turn unchanged |
| F7 | Notification fatigue: pages ignored (SRE), 49–96 % overrides (JAMIA), stress (Mark 2008); silence causes anxiety (Pielot 2017) | Volume without actionability, or no urgent lane | Owner tunes out wakes, or disables holds | Immediate `ask` / `error`, held `done` / `report`, one digest line with ask ids | ADR-018; slice 2 | Digest format test: counts by kind and due ask ids; `ask` / `error` never held by slice 2 |
| F8 | Two sessions "can exchange thousands of messages without a prompt from you" (Claude Code); gratitude loop (AutoGen) | No per-sender bound | Worker ↔ orchestrator `ask` / `answer` / `relay` | Existing: 2 KB lines, holds, 3 Stop blocks, 6 h waker cap. Gap: no per-sender cap or dedupe | **line 6a** (backlog card) | Card: drop identical consecutive lines per sender; cap unacked lines per sender; `msg send` reports `refused` |
| F9 | Edit loops (23.4 % of SWE-agent failures); step repetition (15.7 %, MAST); StuckDetector false positives on fixed thresholds (#762) | Repetition invisible to the agent | A worker looping with output looks `working` | Existing: 15 min blocked reminder, ADR-020 watchdog for runs, `reap`. Gap: no stuck detection on a live worker | **line 6b** (backlog card) | Card: repeated identical tool calls or pane tail N× → `error` line to the parent; thresholds in config |
| F10 | Cost runaway: "about 15× more tokens" (Anthropic), "approximately 7x" (Claude teams, plan mode), one Cursor session $600, "always run in Max Mode" | Full-context turns per message; no per-session budget | Long orchestrator sessions | Tiers (ADR-010), cap (ADR-015), `restart --fresh` (ADR-009), holds (ADR-018); slices 2–3 cut injected bytes | existing; slice 2–3 | Slice 3 size cap test (≤ 1 KB); `hooks/test.sh` digest ≤ 1 line on a human prompt |
| F11 | Shared files / shared board: "Two teammates editing the same file leads to overwrites"; status lag "blocks dependent tasks"; controller fights (k8s SSA); commits to another agent's branch (Cursor forum) | Several writers on one file or field | Only if B or C add writers | Worktree + branch per worker, push guard (ADR-019), one card = one file (ADR-016), one writer per record (ADR-011) | unchanged | n/a (B / C rejected or deferred) |
| F12 | HITL wait not durable: node re-runs on resume (LangGraph), in-memory await broke "on every timeout in the stack" (CrewAI #2051) | Wait held in process memory | A worker blocked on an `ask` across a restart | Durable inbox line + sticky `blocked` on the record; `answer` lifts it | ADR-011 / ADR-018 | existing `wake_plan` truth table rows for `blocked` |
| F13 | Never asks: Devin "never suggested … the problem was somewhere else" (Answer.AI); "fail to ask for clarification" 6.8 % (MAST); Factory disables `AskUser` for subagents | No escalation path, or one removed for quiet | Removing `ask` to cut turns | Keep `ask` immediate and rare; spec carries decisions | ADR-018; slice 2 keeps `ask` outside the holds | Digest names due ask ids; `ask` wakes at once once presence clears |
| F14 | Two encodings of one state: Devin SDK `blocked` vs REST `running` + `waiting_for_user`; idle notification "sometimes carries the substantive reply" (#60199) | Shape drift across readers | Option B migration (`done` line → record field) | If B: one shape, explicit dual-read window, feed contract test | only if B | n/a now |

**Does the recommended option repeat a known failure?** No. A keeps the
guards that already exist (F1, F5, F6, F7, F11, F12, F13) and adds acceptance
tests for the two risks it introduces (F2, F3). It leaves two gaps that no
slice covers and that the analogues show are real: a per-sender inbox bound
(F8) and worker stuck detection (F9). Both are small, independent of the
slices, and go to the decision card as line 6.

## Sources

Repo: ADR-004, 009, 010, 011, 016, 018, 019, 020, 021; cards `278-orch-token-
workflow`, `orch-token-leftover`, `402-msg-delivery-ghost-text`,
`444-wake-live-cursor-after-done`, `482-cdamux-live-board`; issues #273, #274,
#275, #276, #278, #402, #479; `cdamux/docs/{architecture,events,say}.md`;
`cdamux/crates/cdamux-core/src/{msg,tmux,say,restore,live_board,state}.rs`;
`cdamux/hooks/{status,ledger}.js`; `skills/core/cda-dev/scripts/lib/{cdamux_state,graph}.sh`;
`skills/core/cda-orchestrator/SKILL.md`; PR #489.

Web (V = primary page read 2026-12-07; M = official page read from a public
mirror; C = first-pass statement corrected). Paywalled paper bodies (Hearsay-II,
Nii, Iqbal & Horvitz figures) were verified at abstract level only; no body
figure from them is quoted.

1. V Claude Code subagents — <https://code.claude.com/docs/en/sub-agents>
2. V Claude Code agent teams — <https://code.claude.com/docs/en/agent-teams>;
   costs — <https://code.claude.com/docs/en/costs>
3. V Claude Code cross-session messaging — <https://code.claude.com/docs/en/cross-session-messaging>;
   errors — <https://code.claude.com/docs/en/errors>
4. V OpenAI Codex: launch (2025-05-16) <https://openai.com/index/introducing-codex/>,
   upgrades (2025-09-15) <https://openai.com/index/introducing-upgrades-to-codex/>,
   cloud / Slack / GitHub / changelog — <https://learn.chatgpt.com/docs/cloud>,
   <https://learn.chatgpt.com/docs/third-party/slack>, <https://learn.chatgpt.com/docs/changelog>
   (`developers.openai.com/codex` redirects there)
5. V Cursor Cloud Agents — <https://cursor.com/docs/cloud-agent> (redirects to
   `docs.grok.com/build/agents-window/cloud-agent`), release notes
   <https://cursor.com/docs/release-notes/cloud-agents>; forum threads with staff
   replies: wrong-branch commits (2025-11-13) <https://forum.cursor.com/t/142454>,
   Max Mode cost (2026-03-26) <https://forum.cursor.com/t/155951>, $600 session
   (2026-03-29) <https://forum.cursor.com/t/156172>
6. V GitHub Copilot cloud agent — <https://docs.github.com/en/copilot/concepts/coding-agent/coding-agent>,
   <https://docs.github.com/en/copilot/concepts/agents/coding-agent/risks-and-mitigations>,
   troubleshooting; changelog 2025-07-10 (one premium request per session),
   2025-10-28 (mission control, steering), 2026-03-13 (optional workflow approval)
7. V Factory Droids — <https://docs.factory.com/harness/subagents>,
   <https://docs.factory.com/missions/overview> (`docs.factory.ai` redirects there)
8. V LangGraph interrupts — <https://docs.langchain.com/oss/python/langgraph/interrupts>;
   graph API (`recursion_limit`) — <https://docs.langchain.com/oss/python/langgraph/graph-api>;
   persistence — <https://docs.langchain.com/oss/python/langgraph/persistence>;
   LangChain blog, Chase, 2025-06-16 — <https://www.langchain.com/blog/how-and-when-to-build-multi-agent-systems>;
   AWS prescriptive guidance — <https://docs.aws.amazon.com/prescriptive-guidance/latest/agentic-ai-frameworks/langchain-langgraph.html>
9. V Microsoft Agent Framework, migration from AutoGen (2026-10-26) —
   <https://learn.microsoft.com/en-us/agent-framework/migration-guide/from-autogen/>
10. V Azure AI agent design patterns (2026-12-04) —
    <https://learn.microsoft.com/en-us/azure/architecture/ai-ml/guide/ai-agent-design-patterns>
11. V CrewAI flows, tasks, human input, hierarchical —
    <https://docs.crewai.com/en/concepts/flows>, <https://docs.crewai.com/en/concepts/tasks>,
    <https://docs.crewai.com/en/learn/human-input-on-execution>,
    <https://docs.crewai.com/en/learn/hierarchical-process>; issues `crewAIInc/crewAI`
    #2051 (async HITL, 2025-02 → comment 2026-09-02), #4783 (manager never
    delegates, 2026-03), #8368 (manager delegates to itself, 2026-10); C: `human_input`
    is a final-answer review; AWS guidance —
    <https://docs.aws.amazon.com/prescriptive-guidance/latest/agentic-ai-frameworks/crewai.html>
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
15. V (abstract) Erman, Hayes-Roth, Lesser, Reddy, "The Hearsay-II Speech-Understanding
    System", ACM Computing Surveys 12(2), 1980-06 — <https://doi.org/10.1145/356810.356816>;
    Nii, "Blackboard Systems" parts 1–2, AI Magazine 7(2)–7(3), 1986 —
    <https://doi.org/10.1609/aimag.v7i2.537>, <https://doi.org/10.1609/aimag.v7i3.550>;
    control bottleneck: Decker, Garvey, Humphrey, Lesser, "Effects of Parallelism on
    Blackboard System Scheduling", IJCAI-91 — <https://www.ijcai.org/proceedings/1991/3>
16. V SQS visibility timeout and standard queues —
    <https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-visibility-timeout.html>,
    <https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/standard-queues.html>
    (C: the pages say "handle messages that might arrive more than once", not "idempotent")
17. V Orleans overview (2026-06-29) — <https://learn.microsoft.com/en-us/dotnet/orleans/overview>;
    V Erlang processes, supervisors, efficiency guide (OTP 29.1.3) —
    <https://www.erlang.org/doc/system/ref_man_processes.html>,
    <https://www.erlang.org/doc/system/sup_princ.html>,
    <https://www.erlang.org/doc/system/eff_guide_processes.html>
18. V Kubernetes controllers, API concepts, CRD status subresource, Leases, server-side
    apply — <https://kubernetes.io/docs/concepts/architecture/controller/>,
    <https://kubernetes.io/docs/reference/using-api/api-concepts/>,
    <https://kubernetes.io/docs/tasks/extend-kubernetes/custom-resources/custom-resource-definitions/>,
    <https://kubernetes.io/docs/concepts/architecture/leases/>,
    <https://kubernetes.io/docs/reference/using-api/server-side-apply/>;
    hot loop / resync guards: controller-runtime `pkg/cache` (10 h SyncPeriod, 10 %
    jitter) <https://pkg.go.dev/sigs.k8s.io/controller-runtime/pkg/cache>, client-go
    workqueue rate limiters (5 ms → 1000 s); C: one writer per status is a kubebuilder
    convention — <https://book.kubebuilder.io/reference/good-practices>
19. V `git update-ref` — <https://git-scm.com/docs/git-update-ref>
20. V (abstract) Mark, Gudith, Klocke, "The Cost of Interrupted Work: More Speed and
    Stress", CHI 2008 — <https://doi.org/10.1145/1357054.1357072>
21. V gitattributes `merge=union`, `git notes`, `git worktree` —
    <https://git-scm.com/docs/gitattributes>, <https://git-scm.com/docs/git-notes>,
    <https://git-scm.com/docs/git-worktree>
22. V Cognition, Walden Yan, "Don't Build Multi-Agents", 2025-06-12 —
    <https://cognition.com/blog/dont-build-multi-agents>
23. V Cognition, Walden Yan, "Multi-agents, working", 2026-04-22 —
    <https://cognition.com/blog/multi-agents-working>
24. V Devin docs: `SessionStatus`, `StatusEvent`, v3 sessions API, Slack, advanced
    capabilities (managed Devins), usage —
    <https://docs.devin.ai/sdk/reference/variables/SessionStatus.md>,
    <https://docs.devin.ai/sdk/reference/interfaces/StatusEvent.md>,
    <https://docs.devin.ai/api-reference/v3/sessions/get-enterprise-session.md>,
    <https://docs.devin.ai/integrations/slack.md>,
    <https://docs.devin.ai/work-with-devin/advanced-capabilities.md>,
    <https://docs.devin.ai/admin/billing/usage.md>; Devin 2.0 (2025-04-03)
    <https://cognition.com/blog/devin-2>, Devin 2.1 confidence scores (2025-05-15)
    <https://cognition.com/blog/devin-2-1>, 2025 performance review (2025-11-14)
    <https://cognition.com/blog/devin-annual-performance-review-2025>
25. V Anthropic, "How we built our multi-agent research system", 2025-06-13 —
    <https://www.anthropic.com/engineering/multi-agent-research-system>
    (C: it does not say "agents continued running after one failure")
26. V A2A spec v1.0 and issues `a2aproject/A2A` #1381 (long-poll, 2026-01), #1988
    (push config security, 2026-06), #2061 (`input-required` semantics, 2026-07),
    #2568 (one answer per input request, 2026-12) —
    <https://a2a-protocol.org/latest/specification/>, <https://github.com/a2aproject/A2A/issues/1381>,
    <https://github.com/a2aproject/A2A/issues/1988>, <https://github.com/a2aproject/A2A/issues/2568>
27. V Google SRE book ch. 6 "Monitoring Distributed Systems" and ch. 11 "Being On-Call" —
    <https://sre.google/sre-book/monitoring-distributed-systems/>,
    <https://sre.google/sre-book/being-on-call/>; van der Sijs et al., "Overriding of
    Drug Safety Alerts in Computerized Physician Order Entry", JAMIA 13(2), 2006 —
    <https://pmc.ncbi.nlm.nih.gov/articles/PMC1447540>; Iqbal & Bailey, "Effects of
    intelligent notification management on users and their tasks", CHI 2008 —
    <https://doi.org/10.1145/1357054.1357070>; Pielot & Rello, "Productive, Anxious,
    Lonely: 24 Hours Without Push Notifications", MobileHCI 2017 —
    <https://arxiv.org/abs/1612.02314>; Fitz et al., "Batching smartphone
    notifications can improve well-being", Computers in Human Behavior 101, 2019 —
    <https://doi.org/10.1016/j.chb.2019.07.016>; Slack DND
    <https://slack.com/help/articles/214908388>, Teams presence
    <https://learn.microsoft.com/en-us/microsoftteams/presence-admins>
28. V Cemri et al., "Why Do Multi-Agent LLM Systems Fail?" (MAST), arXiv 2503.13657,
    v3 2025-10-26 — <https://arxiv.org/abs/2503.13657> (per-mode frequencies from § 4;
    category sums are ours, not the authors')
29. V `anthropics/claude-code` issues: #25383 (read before delivered, 2026-02),
    #29271 (idle vs dead, 2026-02), #55586 (duplicate teammates after compaction,
    2026-05), #60199 (shutdown, reply in idle notification, 2026-05), #76021
    (notifications injected twice, 2026-07), #76500 (5–62 min delays, lost final
    reports, open), #86090 (named teammate final text lost, 2026-08), #93672
    (`idle_prompt` while subagents run, closed 2026-10) —
    <https://github.com/anthropics/claude-code/issues/76500> and siblings. Most are
    closed by the stale bot, not by a fix; treat as reports, not resolutions
30. V Answer.AI, Husain, Flath, Whitaker, "Thoughts On A Month With Devin", 2025-01-08 —
    <https://www.answer.ai/posts/2025-01-08-devin.html>
31. V AutoGen README (archived 2026-11-20) <https://github.com/microsoft/autogen>; issues
    #108 (infinite loops, 2023-10), #7471 (SelectorGroupChat livelock, 2026-03), #7265
    (production reliability, 2026-02); FAQ "gratitude loop"
    <https://microsoft.github.io/autogen/0.2/docs/FAQ>; termination
    <https://microsoft.github.io/autogen/stable/user-guide/agentchat-user-guide/tutorial/termination.html>;
    Microsoft Agent Framework announcement (2025-10-01)
    <https://devblogs.microsoft.com/foundry/introducing-microsoft-agent-framework-the-open-source-engine-for-agentic-ai-apps/>;
    OpenAI Swarm README <https://github.com/openai/swarm>; Agents SDK running agents
    <https://openai.github.io/openai-agents-python/running_agents/>
32. V OpenHands stuck detector <https://docs.openhands.dev/sdk/guides/agent-stuck-detector>,
    false positives `OpenHands/software-agent-sdk` #762 (2025-10 → 2025-12), delegation
    <https://docs.openhands.dev/sdk/guides/agent-delegation>; Yang et al., "SWE-agent",
    arXiv 2405.15793 v3 — <https://arxiv.org/abs/2405.15793>; MetaGPT arXiv 2308.00352;
    ChatDev arXiv 2307.07924
33. V Claude Code hooks (`stop_hook_active`, 8-continuation cap, `UserPromptSubmit`
    context) — <https://code.claude.com/docs/en/hooks>; terminal-typed wakes:
    Anhaia, "Your half-typed prompt lives inside the agent…" (DEV, dated "Oct 31",
    year not shown on the page) —
    <https://dev.to/gabrielanhaia/your-half-typed-prompt-lives-inside-the-agent-not-the-terminal-injected-commands-hit-it-2011>;
    Codeman, "Claude Code ignores Enter from tmux send-keys" (2026-09-25) —
    <https://getcodeman.com/guides/claude-code-enter-key-ignored-tmux>;
    `anthropics/claude-code` #40168 (send-keys before the shell is ready, 2026-03).
    Secondary (practitioner), not relied on for any claim
