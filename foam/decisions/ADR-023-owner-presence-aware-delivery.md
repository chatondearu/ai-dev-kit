# ADR-023 — Owner-presence-aware delivery and digest-first wakes

- **Status**: accepted (owner decision 2026-12-07, card
  [[../board/orch-v2-decision|orch-v2-decision]] lines 1–6, all first options);
  rule 1 implemented 2026-12-07 (card [[../board/orch-presence-wake|orch-presence-wake]]);
  rules 2–3 implemented 2026-12-07 (card [[../board/orch-human-turn-digest|orch-human-turn-digest]]);
  rule 4 implemented 2026-12-07 (card [[../board/orch-cdamux-digest|orch-cdamux-digest]])
- **Date**: 2026-12-07
- **Cards**: [[../board/orch-presence-wake|orch-presence-wake]] (rule 1),
  [[../board/orch-human-turn-digest|orch-human-turn-digest]] (rules 2–3),
  [[../board/orch-cdamux-digest|orch-cdamux-digest]] (rule 4); outside this
  ADR: [[../board/orch-inbox-sender-bound|orch-inbox-sender-bound]],
  [[../board/worker-stuck-detector|worker-stuck-detector]]
- **Tags**: #architecture #cdamux #cost
- **Amends**: [[ADR-018-message-delivery-wake-line|ADR-018]] §4 (quiet window,
  "a prompt always takes the whole unread inbox")
- **Study**: [[../research/orchestration-v2|Orchestration v2 study]], card
  [[../board/orch-v2-decision|orch-v2-decision]]

## Context

The owner asked (2026-12-07) whether orchestration needs a v2 (shared board,
orchestrator pulls) instead of more v1 fixes. The study found that the state
blackboard already exists (`$CDAMUX_HOME/agents`, `runs`, foam cards, the
`GET /v1/board` projection) and that the remaining pain is **when** and **how**
inbox lines reach the orchestrator while a human is at the same pane:

- The waker measures idleness as `now - window_activity` (pane **output**), never
  human **input**. A draft left untouched for 60 s is submitted with the wake
  line appended (ADR-018 consequence; `#402` makes draft detection impossible).
- The owner's own prompt carries the whole unread inbox, due or not (ADR-018 §4),
  so a question to the orchestrator returns a reply mixed with worker traffic.
- After a human turn, the `Stop` hook can continue the turn up to three times
  with up to 8 KB of bodies each: the owner sees a second chunk after the reply.

ADR-018 (2026-12-07 amendment) already holds `done` 5 min and `report` 30 min.
This ADR adds a **presence** signal and a **digest** so a human turn stays a
human turn. It changes nothing in the inbox format, kinds, or `msg send`.

A failure pass (study § 6, 2026-12-07, primary sources) checked whether this
shape failed elsewhere. It is the shape the hosted agents converged on after
their own failures: Cursor dropped turn-finished pushes and keeps only "when an
agent asks a question or needs your approval" (2026-08); Claude Code shows
incoming messages as a one-line preview; HCI measured that deferring
notifications to a breakpoint "reduces frustration and reaction time relative
to delivering them immediately" (Iqbal & Bailey 2008). The documented failures
near this design are delivery-mechanics bugs, listed below with the guard each
rule carries.

## Decision

1. **Presence holds the wake line.** `wake_plan` adds a third input beside
   `turn` and pane quiet: the newest `client_activity` of the tmux clients
   attached to the host session (`tmux list-clients -t <session> -F
   '#{client_activity}'`). A keystroke in the last `wake_presence_secs`
   (`[orchestrator].wake_presence_secs`, env `CDAMUX_WAKE_PRESENCE_SECS`,
   default 30) is `WakePlan::After(presence)`. No attached client, or a client
   quiet longer than that, keeps today's rule. Applies to every typed paste:
   wake line, `say`, turn-end `drainSay`. The 60 s pane-quiet rule stays.
2. **A human prompt carries a digest line, not bodies** (orchestrators only).
   On an orchestrator, `UserPromptSubmit` injects the bodies only when the
   prompt is the wake line (`📨 N`); for any other prompt it injects one line:
   `inbox: <n> unread — <k> ask (<ids>), <k> error, <k> done, <k> report`,
   acks nothing, and the lines stay due under the ADR-018 policy. The
   orchestrator reads them with `cdamux msg read --ack` when the human's
   request needs them, else they ride the next wake. Workers keep ADR-018: a
   spawn prompt or a `cdamux send --enter` nudge is a prompt too, and it still
   carries the bodies.
3. **Stop hand-over after a human turn only for `ask` / `error`** (orchestrators
   only). The hook records `turn_kind` (`wake` | `human` | `say`) at an
   orchestrator's prompt submit. At `Stop`, a `human` or `say` turn hands over
   only when an `ask` / `error` is unread (then the whole inbox rides, one
   cursor); `answer` / `relay` / `done` / `report` wait for the waker, due or
   not (rule 1 decides the moment). A `wake` turn and every worker turn keep
   today's hand-over (3 blocks at most).
4. **`cdamux digest [--agent <id>]`** prints at most 1 KB: one line per live
   worker of the caller (name, status, age, last message kind and age, PR
   number and state when recorded), unread counts by kind, due asks with ids.
   It reads agent records and the inbox; it writes nothing. The skill's Status
   turn uses it instead of `worker ls` + `board refresh`; rule 2 reuses its
   counts. As shipped: "live" means every recorded worker whose host is still
   set, marked `live` or `dormant` (tmux session gone); a reaped or killed
   worker (host cleared) is absent. Age is the time since its record was last
   written. Due asks are unread asks plus asks of a listed worker with no
   `answer` / `relay` back. Order: the counts line (the same line as rule 2; it
   names the unread ask ids, so a cut never hides one), due asks, workers; past
   1 KB whole lines are cut from the end (amended 2026-12-07, #495 review).
   Amended 2026-12-20 (#788): the digest also lists the caller's child
   orchestrators as `orch` rows, and `worker peek` reads them.

Not changed: the inbox files, kinds, size caps, the `done` / `report` holds,
`msg read --ack`, the events journal, foam as the kanban (ADR-016), the
projection (ADR-021), the worker boundary (ADR-019).

## Known failure modes and guards

Documented elsewhere (study § 6.3 has sources and root causes); each rule above
ships with the test that proves its guard. Issue numbers are
`anthropics/claude-code`, except ai-dev-kit #402 (this repo).

| # | Failure elsewhere | Rule | Guard | Acceptance |
| - | ----------------- | ---- | ----- | ---------- |
| F1 | Line marked read before delivery, never retried; teammate "permanently frozen" (#25383) | 2 | The digest acks nothing; bodies are acked only when a hook returns them (ADR-018 §3) | `hooks/test.sh`: human prompt with unread lines → one digest line, cursor unchanged |
| F2 | Delivery only at turn boundaries: 5–62 min delays, final report "never arrives" (#76500, #86090) | 1, 2 | The hold pauses only the typed wake; the next human prompt names due asks; the 15 min reminder still fires | `delivery_tmux`: keystrokes stop → wake within `wake_presence_secs` + quiet; a due ask is in the digest line of the next human prompt |
| F3 | One notification injected twice; 34 of 39 user messages were notifications (#76021) | 2, 3 | Digest = counts and ids, never bodies; bodies ride one wake | `hooks/test.sh`: digest then wake → each body once, cursor advanced once |
| F4 | Lead re-spawns teammates it believes missing: 10–151 duplicates after compaction (#55586); idle vs dead indistinguishable (#29271) | 4 | Membership is read from `agents/*.json` through `digest`, never from the conversation | Golden fixture with live, dormant, reaped workers → first two listed with age; skill: spawn only after `digest` |
| F5 | Typed Enter submits a draft or accepts a dialog default (ai-dev-kit #402; practitioner write-ups) | 1 | `client_activity` presence on top of `turn` (ADR-018) and the ADR-019 dialog rule | `delivery_tmux` with a fake attached client → no paste until 30 s after the last key; no client → today's rule |
| F6 | Stop hook blocks on a condition that never resolves (Claude Code hooks docs, `stop_hook_active`, 8-cap) | 3 | `MAX_STOP_BLOCKS = 3`; `handover_held` when nothing due | `hooks/test.sh`: orchestrator human turn with only `done` / `report` / `answer` / `relay` → turn ends, `handover_held` logged; wake turn unchanged |
| F7 | Notification fatigue: alerts "second-guess[ed], skim[med], or even ignore[d]" (SRE), 49–96 % overrides (JAMIA); silence breeds anxiety (Pielot 2017) | 2, 3 | Urgent lane stays immediate (`ask` / `error`); the rest is one line | Digest format test; rules 2–3 never hold `ask` / `error` |
| F10 | Cost runaway: "about 15× more tokens" (Anthropic), one Cursor session $600 | 2, 4 | Fewer bytes per human turn; one ≤ 1 KB read | Size cap test on `digest`; digest ≤ 1 line on a human prompt |
| F13 | Workers that never ask: Devin "never suggested … the problem was somewhere else" (Answer.AI); "fail to ask for clarification" 6.8 % (MAST) | 2 | `ask` stays immediate and visible in the digest | Digest names due ask ids |

Outside this ADR (decision card line 6): a per-sender inbox bound (F8) and a
worker stuck detector (F9). F8 shipped 2026-12-07 (card
[[../board/orch-inbox-sender-bound|orch-inbox-sender-bound]]): `msg send`
refuses a line that repeats the sender's newest unread line in that inbox
(same kind, text and ref), and any line once the sender holds
`[orchestrator].sender_max_unread` unread lines there (default 20, `0` = off;
never an `ask` / `error`, never a line to the sender's own inbox);
stdout `refused`, exit 2, hook log `refused`, nothing appended. The
recipient's ack lifts both. F9 shipped 2026-12-07 (card
[[../board/worker-stuck-detector|worker-stuck-detector]]): the `state tick`
pass sends a `working` worker's parent one `error` (sender `cdamux-stuck`, the
worker's status kept) per episode when its last
`[orchestrator].stuck_repeat_calls` tool calls are identical (default 5, hook
log `tool` lines: name plus input hash; a run with a mean gap over
`stuck_repeat_max_gap_secs`, default 60, is a poll, and a run whose last
call is older than the quiet window has ended) or its pane tail, letters only, is
unchanged for `stuck_quiet_mins` while `turn` is `running` (default 20); `0`
turns a rule off. Claude workers log tool calls through a new `PreToolUse`
hook that skips `node` outside cdamux panes.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| v2: board / blackboard as the coordination medium, reconcile loop in cdamuxd, orchestrator pulls on a timer | A pull with nothing new is a billed turn on the whole conversation; edge-triggered wakes are strictly cheaper. Needs a daemon (ADR-004 keeps it optional) and a rewrite of ADR-011 §4 / ADR-018 / hooks / orch.sh / Neomind feed. Standing preference 2026-11-13: no transport redesign |
| Detect a draft in the pane capture | Claude Code ghost text reads as typed text (ai-dev-kit #402); `client_activity` sees keystrokes, not pixels |
| Never type into the orchestrator pane (hooks only) | An idle orchestrator sleeps until the human writes (rejected in ADR-011 §4) |
| Inject bodies on every human prompt (status quo) | The owner's reply is a digest of their question plus worker traffic; they cannot ask a quick question without triggering an ack turn |
| A per-orchestrator markdown work board written by the orchestrator | Two writers on one card, git churn per status change; the `orch:<id>` scope of the projection already gives that view |
| `done` as state only, no inbox line (v1.5) | Saves one ≤ 2 KB line already coalesced; the digest gives the live PR state anyway. Not worth the orch.sh / preamble / skill change now |

## Consequences

- **Positive**: no paste while the owner types; a human turn answers the human;
  one cheap read gives the orchestrator the live picture; fewer and smaller
  injections per turn.
- **Negative**: an `ask` waits while the owner keeps typing (bounded by the
  presence window plus pane quiet; the 15 min blocked reminder still fires);
  two more fields on the agent record (`turn_kind`) and config (`wake_presence_secs`);
  `wake_plan` truth table, `delivery_tmux` and `hooks/test.sh` grow.
- **Constraint**: non-Claude clients keep the wake line `📨 N — cdamux msg read
  --ack` (ADR-018 GO 6); rule 1 applies to them, rules 2–3 do not (no prompt hook
  trusted).

## References

- Study: [[../research/orchestration-v2|foam/research/orchestration-v2]]
- Code: `cdamux/crates/cdamux-core/src/msg.rs` (`wake_plan`, `hold`), `digest.rs`,
  `tmux.rs` (`window_activity`, `send_to_session`), `hooks/status.js`,
  `hooks/ledger.js` (`takeUnread`, `MAX_STOP_BLOCKS`), `say.rs`
- [[ADR-011-cdamux-unified-state-model|ADR-011]], [[ADR-018-message-delivery-wake-line|ADR-018]],
  [[ADR-021-cdamux-live-board|ADR-021]]; issues #402, #273, #278
- External (verified 2026-12-07, full list in the study § Sources): Cursor
  Cloud Agents release notes 2026-08-31; Claude Code agent teams, cross-session
  messaging and hooks docs; `anthropics/claude-code` #25383, #29271, #55586,
  #76021, #76500, #86090; Iqbal & Bailey CHI 2008; Google SRE book ch. 6;
  Cemri et al. 2025 (MAST); Answer.AI 2025-01-08
