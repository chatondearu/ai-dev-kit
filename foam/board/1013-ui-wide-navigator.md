---
title: "feat(cdamux): wide navigator, tree and graph side by side (UI redesign slice 8)"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1013
blocked_by: [1011]
---

## Goal

From 160 columns, `cdamux nav` shows the tree and the graph side by side.

Plan: [[../plans/PLAN-1005-cdamux-tui-redesign]] § Slice 8 · brief: issue body

## Acceptance

- [ ] Snapshots at 159 and 160 columns; the existing 40x16 one unchanged.
- [ ] A click on a row and a click on a card each select the right item (tests).
- [ ] Below 160 columns the graph is neither loaded nor refreshed (test).
- [ ] No pane of an agent session is split or joined (ADR-014).
- [ ] Docs describe the wide layout; `bash scripts/verify.sh` green.
