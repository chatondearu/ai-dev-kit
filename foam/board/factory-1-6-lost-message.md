---
title: "feat(cdamux): an undelivered message or a silent worker is noticed"
status: in-review
priority: P1
updated: 2026-12-31
---

## Goal

No message stays unread and no worker stays idle without somebody knowing.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.6 · tier `large`. The wake is repeated,
never the message ([[../decisions/ADR-018-message-delivery-wake-line|ADR-018]]): a short
amendment ships with this card.

## Acceptance

- [ ] A message unread after a set delay causes one new wake, then one error to the parent;
      never a second wake
- [ ] A worker idle without `done`, or whose background task died, is reported once
- [ ] An answer given by the orchestrator does not come back to its own inbox
- [ ] A delay of 0 restores today's behaviour
- [ ] The docs say what idle detection can see for each client
- [ ] `bash scripts/verify.sh` green
