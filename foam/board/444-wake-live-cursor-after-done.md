---
title: "fix(cdamux): wake live Cursor after kind=done instead of inbox"
status: done
priority: P1
updated: 2026-12-03
github_issue: 444
---

## Goal

After a worker sends `kind=done`, a live pane must still receive `relay`/`answer` via the ADR-018 wake line (`📨`), not `inbox`. Never paste a message body (`cdamux send`).

## Acceptance

- [ ] Cursor (or fake) agent `status=done`, `turn=ended`, live pane, quiet → `relay` is `scheduled` or `woken`, not `inbox`
- [ ] `needs_input` still `inbox` / After
- [ ] ADR-018 amendment; `wake_plan` + `delivery_tmux` tests; architecture + orchestrator skill line

## Follow-up (2026-12-14)

An `answer` to an idle Cursor pane waiting on a background watcher stayed
`scheduled` and was never delivered (rebase request for the consumer
project's PR 344; there is no kit PR 344). This card
is the wake after `kind=done`. The stall is [[cursor-grok-worker-parity]] item 3.
