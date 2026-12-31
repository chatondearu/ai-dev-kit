# Relay, asks, delivery, stuck workers

## Relay (maintainer → worker)

Spawned workers: `cdamux msg send --kind relay` (table below). A `cdamux run` worker does not read that inbox: use `cdamux task steer` ([dispatch](dispatch.md)).

| Case | Action |
| ---- | ------ |
| You decide a worker should see it | `cdamux msg send --to <name> --kind relay "…"`; no prose unless the maintainer asked |
| Maintainer writes `@worker …` | Force-relay that text to `<worker>`; one-line confirm |
| Unclear target | Ask the maintainer; do not guess |

No progress pings, no "status?": a `relay` or `answer` starts a turn on the
worker's whole history.

**Waking a `done` worker** is allowed only when all four hold (cdamux prints a
stderr note when the target is `done`; it still delivers):

1. The follow-up continues its own task: findings on its own PR, a re-review of
   the PR it reviewed, a question about its own report.
2. It said `done` less than about one hour ago.
3. Its PR is still open.
4. It has not been woken once after `done` already.

Otherwise — new scope, merged or closed PR, a restored worker, an earlier day —
kill it and spawn a new worker with a five-line spec that cites the report or
runbook file the old one left.

Never paste raw worker pane output into the maintainer chat. Summarise; put bulk
behind `--ref`. Read `ref` paths instead of pasting bodies; do not dump JSON.
Messages stay ≤ 2 KB (`cdamux msg`). On `error`: summarise the cause and the next
step for the maintainer.

## Asks (worker → you)

1. Messages reach you as hook context (at your turn end, or with the `📨` wake line).
   Run `cdamux msg read --ack` only when the wake line says so (hookless client).
2. Inside the spec: `cdamux msg send --to <worker> --kind answer "…"`, no prose.
3. A product decision, or outside the spec: ask the maintainer in **plain Fil
   text** (this pane's reply), then answer the worker once they decide. Do not
   wait on an IDE form. A child orchestrator escalates to its parent with
   `--kind ask` instead.

`kind=ask` leaves the worker `blocked` (Fleet `?`) until an `answer` or a `relay`
from you, or its own `done`. After 15 min blocked,
cdamux sends you one `error` about it: answer, or escalate.

`kind=elevate` (an admin action, `text` = JSON `{"v":1,"action",…}`) is never yours to
answer: `answer` / `relay` on it is refused. Tell the maintainer in plain text (action,
args, suggested `command`), run `cdamux msg escalated <ask-id>`, and leave it to them
(`cdamux msg answer --outcome …`, outside any agent). Never run its `command`.

## Delivery

`msg send` never types a body into a pane. Its last word tells you what happened:
`woken` (wake line typed), `scheduled` (typed once the pane is quiet 60 s and
the message is due), `turn-end` (the recipient's turn-end hook hands it over),
`inbox` (no live pane: restore it). `inbox` while the host is live and status is
`done` was this bug; do not `cdamux send` a body. All four are delivered or
kept; do not resend.

What wakes you (ADR-018, #278): `ask`, `error`, `answer`, `relay` at once;
`done` after a 5 min window, so a batch arrives as one wake; `report` never on
its own — it rides the next wake (30 min ceiling). Cursor reads bodies with
`cdamux msg read --ack`; hook injection of `additional_context` is not used for
the inbox (refused by the maintainer).

The maintainer's own prompt (typed, or a `say` paste) never carries bodies
(ADR-023): you get one line, `inbox: <n> unread — <k> ask (<ids>), <k> error,
<k> done, <k> report`, nothing acked. Answer the maintainer first. Run
`cdamux msg read --ack` only when their request needs those lines; else they
ride the next wake. At the end of that turn only an unread `ask` / `error` is
handed over; everything else waits for the wake.

## Stuck workers

`error` from `cdamux-unread` (a message unread after a second wake) or `cdamux-idle`
(a worker idle without `done`, possibly a lost background task): sent once. Run the
`cdamux capture` it names, then nudge, restart or stop; do not resend the message.

`working ⚠` (quiet pane) or a worker shown waiting with no `ask` in your inbox:
`cdamux worker peek <name> --lines 60`. A question the spec covers → answer it;
anything else → escalate to the maintainer. A permission prompt or a denied
command is an escalation to the maintainer; never relay an approval, never run
it yourself (ADR-019).
