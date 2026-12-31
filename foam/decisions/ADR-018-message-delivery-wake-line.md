# ADR-018 — Message delivery: wake line and hook hand-over, never a pasted body

- **Status**: accepted
- **Date**: 2026-11-23
- **Tags**: #architecture #cdamux #security
- **Amends**: [[ADR-011-cdamux-unified-state-model|ADR-011]] §4 (delivery)
- **Amended by**: [[ADR-023-owner-presence-aware-delivery|ADR-023]] (accepted
  2026-12-07): §4 quiet window gains a presence hold; "a prompt always takes
  the whole unread inbox" becomes a digest line on human prompts (rules 2–3
  implemented 2026-12-07, card [[../board/orch-human-turn-digest|orch-human-turn-digest]])

## Context

`cdamux msg send` pasted a message body, with Enter, into a worker pane when the worker
looked at rest, and typed `C-u` + `📨 N messages` into an idle orchestrator. The
2026-11-23 orchestration audit (C1, H3, M5, M6, M8) found:

- **Lost wakeups**: only `answer` lifted a worker's sticky `blocked`; a `relay`, or an
  answer arriving inside the 10 s quiet window, was never pasted and never retried
  (a worker stalled 2 h 43 min, issue #402 / PR #426).
- **Injection**: a body starting with `/` or `!` runs as a Claude Code command.
- **Safety**: a sticky status hides a permission dialog; a paste's Enter answers it.
- `C-u` wipes a human draft; paste ack ordering lost or repeated lines.

Owner decisions Q1=A, Q21, Q22 (grill 2026-11-23). A local experiment (Claude Code
2.1.296) confirmed that a `Stop` hook printing `{"decision":"block","reason":…}` keeps
the turn going and the model acts on the reason; the re-fired `Stop` carries
`stop_hook_active: true`.

## Decision

1. **No body is ever typed into a pane.** Bodies reach the agent only through hooks.
2. **Turn state is a hook-written field**, `turn` on the agent record, never sticky:
   `running` at prompt submit and permission requests, `ended` at a `Stop` that ends
   the turn (and at a `resume` / `clear` session start), `exited` at session end. For
   Claude Code it, not the display status, says whether a pane is safe to type into; a
   Claude agent with a status but no `turn` yet (startup dialogs) waits.
3. **Mid-turn**: Claude's `Stop` hook reads and acks the unread lines (`cdamux msg read
   --ack --max-bytes 8000`, acking only what it returns) and blocks the stop with the
   full bodies as the reason. Other clients firing the same events (codex) keep the
   unacked digest.
4. **At rest** (`turn: ended`): after ≥ 60 s of pane quiet (`CDAMUX_WAKE_QUIET_SECS`),
   cdamux types only `📨 N messages` + Enter, no `C-u`. Claude's `UserPromptSubmit`
   hook injects the bodies and acks them. A pane not quiet yet gets a detached
   `cdamux msg wake <id>` (one per agent), which also polls mid-turn agents as a
   backstop for a line appended after the `Stop` hook read the inbox. Presence hold
   (ADR-023 rule 1, shipped 2026-12-07): no typed line (wake, `say`, drain) while a
   tmux client attached to the host session had a keystroke in the last
   `wake_presence_secs` (30 s); see `cdamux/docs/architecture.md` § Presence.
5. **Other clients** (Cursor, codex, opencode, or Claude without hooks): `turn` is not
   trusted (Cursor runs queued prompts without a prompt-submit hook). Wake line
   `📨 N messages — cdamux msg read --ack`, only when status is `idle` / unset and the
   pane tail is not a prompt; a sticky status waits in the inbox. This is best effort: a
   Cursor approval dialog that does not look like a prompt and stays static for 60 s
   could take the line (follow-up: wire Cursor's pre-execution hooks to `turn`).
6. **Status**: `answer` or `relay` to a blocked agent lifts it to `idle` and answers its
   ask; a blocked agent's own `done` replaces `blocked` (`error` keeps it: orch.sh
   reports blocked workers as `error`).
7. Message ids are `m-` + 6 base36 chars of the second + 5 random chars; text with
   control characters other than `\n` / `\t` is refused.

## Consequences

- A permission dialog never receives a keystroke from cdamux on a hooked agent.
- A human draft is never wiped; one left untouched for 60 s is submitted with the wake
  line appended. Skipping the wake on a non-empty input line is not possible reliably:
  Claude Code's grey prompt suggestion reads as typed text in a pane capture (#402).
- An interrupted Claude turn fires no `Stop`, so `turn` stays `running`: messages wait
  for the next prompt (safe, the human is there); a resume or `/clear` resets it.
- A `Stop` blocks at most 3 times in a row; past that the turn ends and the rest waits for
  the wake line (a fast peer cannot keep an agent running).
- Hooks act only for the pane's top-level CLI: a nested `claude -p` inherits the agent
  id and would otherwise take the parent's inbox and flip its turn mid-turn.
- `say` (human prompt to an orchestrator) is unchanged: it is the human's own prompt.
- Tests: unit truth tables (`wake_plan`, status effects), `hooks/test.sh`, and
  `cdamux-cli/tests/delivery_tmux.rs` (real binary, hooks and tmux idle time).

## Amendment 2026-11-25 — live Cursor after `kind=done` (#444)

Keep §1 (no body in a pane) and [[ADR-019-worker-permission-boundary|ADR-019]]
(no Enter on a permission dialog / `needs_input` / Trust).

The 2026-11-23 point 5 treated every non-Claude sticky status as `WakePlan::Never`.
After `kind=done`, a live Cursor pane was reported `inbox`; the orchestrator then
pasted a body with `cdamux send` (hit on `cursor-trust` / PR #442 rebase). Point 6
lifted only `blocked`.

- **`wake_plan` (non-Claude):** sticky `done` / `error` on a **live** pane is at rest
  like `idle`. `blocked` stays inbox until `relay` / `answer`. `working` /
  `needs_input` / `pane_input` / `turn: running` still hold the wake.
- **Turn trusted when present:** if `turn` is `Some` on a non-Claude agent (Cursor
  hooks already write it), use the same branch as Claude so a permission dialog with
  `turn: running` is never woken. Slice 2 owns hook wiring; this amendment owns
  `wake_plan` only.
- **Status:** `answer` or `relay` to a live `done` / `error` agent lifts it to `idle`
  (same as `blocked`).
- **Delivery word:** `msg send` reports `inbox` only when there is no live pane or no
  safe moment (`blocked` without `turn`, `turn: exited`). A live host whose plan is
  Now / After / TurnEnd is `woken` / `scheduled` / `turn-end` — a quiet wait is not
  `inbox`.

## Amendment 2026-12-31 — one repeat of the wake, silence is reported

[[../plans/PLAN-factory-throughput|PLAN-factory-throughput]] slice 1.6. Keep §1 and §4 (no
body in a pane, only safe moments) and the inbox format.

- An inbox still unread `unread_delay_mins` (10) after it became due gets **one** more wake
  attempt, and after the same delay again one `error` to the recipient's parent. The wake
  is repeated, never the message. A recipient with no parent is reported in the events feed
  only.
- A worker idle without `done` for `idle_delay_mins` (15) is reported to its parent once
  per status episode. A client's own background tasks are not observed: their loss shows
  as this silence.
- Hooks are silent when every agent is, so §4's waker is joined by one watcher per home
  (`cdamux state watch`) that ticks while something can still become overdue.
- `msg answer` run by the asked agent sends it no `relay` copy.
- `0` turns a rule off.

Rejected: sending the message again (duplicates in the recipient's context); more than one
repeat (a deaf pane stays deaf); watching each client's background tasks (client-specific).

## Amendment 2026-12-07 — wake policy per kind, journal, no Cursor context injection

Closes the decision issue
[#278](https://github.com/chatondearu/ai-dev-kit/issues/278) (map
[#273](https://github.com/chatondearu/ai-dev-kit/issues/273)). Owner GO 2026-12-07 on
the orch-token-workflow report (GO 1, 6 and 7 of 7; the others are in ADR-009, ADR-010,
ADR-011 and ADR-016).

Every message used to wake its recipient as soon as the pane was quiet. On a long-lived
orchestrator each wake is a turn billed on the whole conversation: on the audited day,
heartbeat `report`s and one `done` per worker were most of the turns, and none of them
needed an answer.

**GO 1 — when a message may start a turn depends on its kind.** Sections 1 to 6 above
(no body in a pane, `turn`, quiet window) are unchanged; this only adds a hold.

| Kind | Wakes the recipient |
| --- | --- |
| `ask`, `error`, `answer`, `relay` | At once, as before |
| `done` | Coalesced: once the message is 5 min old (`[orchestrator].done_wake_secs`, env `CDAMUX_WAKE_DONE_SECS`). A batch of workers finishing together costs one turn |
| `report` | Never types a wake line on its own. It rides the next wake or the human's next prompt; ceiling 30 min (`report_wake_secs`, `CDAMUX_WAKE_REPORT_SECS`) so a forgotten inbox still surfaces |

- The window runs from each message's `ts`; the inbox is due when one unread line is.
  `0` makes a kind immediate. The policy applies to every recipient, workers included.
- While nothing is due: the waker waits (`msg send` prints `scheduled`), and a turn end
  hands nothing over: the status hook asks `cdamux msg due` and lets the turn end
  (`handover_held` in the hook log). Without this a held `report` would restart the
  turn at every `Stop`. A hook that cannot ask (older binary) hands over as before.
- ~~A prompt always takes the whole unread inbox, due or not: the wake line, or the
  human's own prompt.~~ **Amended by [[ADR-023-owner-presence-aware-delivery|ADR-023]]
  rules 2–3 (2026-12-07, Claude orchestrators):** only the wake line takes the inbox; a
  human or `say` prompt gets one unacked digest line, and its turn end hands over only
  `ask` / `error` (the rest waits for the wake). Workers keep this rule.
- The 15 min blocked reminder (ADR-011) is now an `error`, not a `report`: it must wake.
  The worker's sticky `blocked` is kept.
- orch.sh heartbeats (ADR-020) stay `report`s: they are liveness for whoever looks, no
  longer a turn. Its run-end message stays a `report` too (sent as the parent itself, a
  `done` would mark the orchestrator `done`); the per-worker `done` / `error` lines carry
  the wake. Until a host runs this cdamux, `ORCH_HEARTBEAT_SECS=1800` limits the cost.
- Not done: a kind that is acknowledged with no model turn at all ("acks with no
  model"); a follow-up, not part of this decision.

**GO 6 — no Cursor `additional_context` for inbox bodies.** Cursor accepts
`additional_context` from `beforeSubmitPrompt` (verified on 3.20.17, board card 237) but
does not document it. The maintainer refused to rest message delivery on it. Cursor
keeps the `📨 N messages — cdamux msg read --ack` line and reads its inbox itself. The
kit's `/kiss` switch may keep using that field: losing it costs a mode switch, not a
message.

**GO 7 — the events journal carries what the human must read.** `msg send` mirrors a
message to an orchestrator inbox into `events.jsonl` (the feed Neomind follows) unless:

- its kind is `report`: never journaled;
- its kind is `done` and its sender is not an orchestrator: a worker's `done` is
  intermediate. Its `status` item (`done`) is still in the feed; its content reaches
  the human in the orchestrator's digest (`reply`).

`ask`, `error`, `answer`, `relay`, and a project orchestrator's one `done` per batch are
journaled as before. Inboxes are unchanged: only the journal copy is dropped. The
orchestrator skill carries the other half: prose only when the maintainer has something
to read, one digest per batch.

Rejected: a per-recipient debounce of every kind (an `ask` must not wait); dropping
`report` from the inbox (a human looking at the inbox still wants the trail); a
filter in the Neomind app (the journal is the contract; the app stays untouched).
