---
title: "feat(cdamux): ask age, PR checks and summary line in Fleet (UI redesign slice 4)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1009
blocked_by: [1006, 1008]
---

## Goal

Fleet shows who waits for the owner, for how long, and which PR is red, and `a` answers.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 4 · brief: issue body

## Acceptance

- [ ] Tests on the ask age: answered, two open asks, an `elevate` ask.
- [ ] Tests on the check state: newer event, newer cache, neither. No `gh` call on the draw or refresh path.
- [ ] `a` answers the worker that asked; without an ask it only shows a status message.
- [ ] At 80 columns the ask badge is never cut.
- [ ] Snapshots at three sizes; `bash scripts/verify.sh` green.
