---
title: "feat(cdamux): cdamux pr watch — CI watch, mergeable and head polling as pr events"
status: done
priority: P2
updated: 2026-12-20
github_issue: 754
blocked_by: [724, 673]
---

## Goal

CI watch (grace 60 s, poll 5 s, bound 1 800 s), mergeable polling and the shared head poll of #744, as `pr` events. Slice 5 of epic #681 (row 18, risk L).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 5]] · brief: first comment of the issue

## Acceptance

- [ ] Table test with a `gh` stub: green, red, none (with and without the marker), timeout, merged during the watch.
- [ ] Head poll waits for the pushed sha, refuses on a third sha and on timeout; it is exposed as one shared helper that #757 wires into the `cdamux merge` rebase path in place of the #731 copy.
- [ ] Every transition is a `pr` event with an idempotency key; `bash scripts/verify.sh` green.
