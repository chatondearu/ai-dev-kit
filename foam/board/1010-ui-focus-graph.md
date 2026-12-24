---
title: "feat(cdamux): focus graph from the task projection, card() widget (UI redesign slice 5)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1010
blocked_by: [1007, 1008]
---

## Goal

The Graph tab follows the Fleet selection and shows its tasks and agents with what they wait for and what waits for them.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 5 · brief: issue body

Two PRs: (1) model and layout in `cdamux-core::focus_graph`; (2) `card()`, `Graph` tab, keys, snapshots, `DESIGN.md`.

## Acceptance

- [x] Model tests: dependencies, workers without a task, session with no run, run known only by its file, cycle.
- [x] Layout tests: ranks left to right, no overlap, each edge ends on two visible cards and crosses none.
- [x] Changing the selection changes the focus; a pinned focus stays.
- [x] The log is read from the last position, only while a graph is visible.
- [x] The step bar is still shown in full screen; snapshots at three sizes; `bash scripts/verify.sh` green.
