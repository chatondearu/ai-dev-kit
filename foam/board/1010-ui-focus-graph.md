---
title: "feat(cdamux): focus graph from the task projection, card() widget (UI redesign slice 5)"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1010
blocked_by: [1007, 1008]
---

## Goal

The Graph tab follows the Fleet selection and shows its tasks and agents with what they wait for and what waits for them.

Plan: [[../plans/PLAN-1005-cdamux-tui-redesign]] § Slice 5 · brief: issue body

## Acceptance

- [ ] Model tests: dependencies, workers without a task, session with no run, run known only by its file, cycle.
- [ ] Layout tests: ranks left to right, no overlap, each edge ends on two visible cards and crosses none.
- [ ] Changing the selection changes the focus; a pinned focus stays.
- [ ] The log is read from the last position, only while a graph is visible.
- [ ] The step bar is still shown in full screen; snapshots at three sizes; `bash scripts/verify.sh` green.
