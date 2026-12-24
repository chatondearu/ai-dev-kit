---
title: "feat(cdamux): global graph across projects (UI redesign slice 6)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1011
blocked_by: [1010]
---

## Goal

One graph shows all running work, one lane per project, with recently finished tasks.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 6 · brief: issue body

## Acceptance

- [x] Tests on `[graph] done_hours`: 5 h shown, 7 h hidden, `0` hides all. Unfinished tasks are shown, except those of an ended run that nothing live holds (PLAN-1005 Risks; maintainer decision, over the issue's "always shown").
- [x] A dependency between two projects is drawn and passes the layout tests.
- [x] 150 nodes in 5 projects lay out without overlap; the PR gives the measured time.
- [x] The selected card is always visible; nothing is drawn outside the pane.
- [x] Snapshots at three sizes; `bash scripts/verify.sh` green.
