# ADR-023 — Owner-presence-aware delivery and digest-first wakes

- **Status**: proposed
- **Date**: 2026-12-07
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

## Decision

1. **Presence holds the wake line.** `wake_plan` adds a third input beside
   `turn` and pane quiet: the newest `client_activity` of the tmux clients
   attached to the host session (`tmux list-clients -t <session> -F
   '#{client_activity}'`). A keystroke in the last `wake_presence_secs`
   (`[orchestrator].wake_presence_secs`, env `CDAMUX_WAKE_PRESENCE_SECS`,
   default 30) is `WakePlan::After(presence)`. No attached client, or a client
   quiet longer than that, keeps today's rule. Applies to every typed paste:
   wake line, `say`, turn-end `drainSay`. The 60 s pane-quiet rule stays.
2. **A human prompt carries a digest line, not bodies.** `UserPromptSubmit`
   injects the bodies only when the prompt is the wake line (`📨 N`); for any
   other prompt it injects one line: `inbox: <n> unread — <k> ask (<ids>), <k>
   error, <k> done, <k> report`, acks nothing, and the lines stay due under the
   ADR-018 policy. The orchestrator reads them with `cdamux msg read --ack`
   when the human's request needs them, else they ride the next wake.
3. **Stop hand-over after a human turn only for `ask` / `error`.** The hook
   records `turn_kind` (`wake` | `human` | `say`) at prompt submit. At `Stop`,
   a `human` or `say` turn hands over only due `ask` / `error` lines; `done` /
   `report` wait for the waker (rule 1 decides the moment). A `wake` turn keeps
   today's hand-over (3 blocks at most).
4. **`cdamux digest [--agent <id>]`** prints at most 1 KB: one line per live
   worker of the caller (name, status, age, last message kind and age, PR
   number and state when recorded), unread counts by kind, due asks with ids.
   It reads agent records and the inbox; it writes nothing. The skill's Status
   turn uses it instead of `worker ls` + `board refresh`; rule 2 reuses its
   counts.

Not changed: the inbox files, kinds, size caps, the `done` / `report` holds,
`msg read --ack`, the events journal, foam as the kanban (ADR-016), the
projection (ADR-021), the worker boundary (ADR-019).

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| v2: board / blackboard as the coordination medium, reconcile loop in cdamuxd, orchestrator pulls on a timer | A pull with nothing new is a billed turn on the whole conversation; edge-triggered wakes are strictly cheaper. Needs a daemon (ADR-004 keeps it optional) and a rewrite of ADR-011 §4 / ADR-018 / hooks / orch.sh / Neomind feed. Standing preference 2026-11-13: no transport redesign |
| Detect a draft in the pane capture | Claude Code ghost text reads as typed text (#402); `client_activity` sees keystrokes, not pixels |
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
- Code: `cdamux/crates/cdamux-core/src/msg.rs` (`wake_plan`, `hold`),
  `tmux.rs` (`window_activity`, `send_to_session`), `hooks/status.js`,
  `hooks/ledger.js` (`takeUnread`, `MAX_STOP_BLOCKS`), `say.rs`
- [[ADR-011-cdamux-unified-state-model|ADR-011]], [[ADR-018-message-delivery-wake-line|ADR-018]],
  [[ADR-021-cdamux-live-board|ADR-021]]; issues #402, #273, #278
