---
title: "feat(cdamux): stuck badge, cost and event tail in the TUI (UI redesign slice 7)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1012
blocked_by: [1009, 1010]
---

## Goal

Rows and cards show a stuck worker and its cost, and `r` shows what happened last.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 7 · brief: issue body

## Acceptance

- [x] The badge follows the existing detector: on at the alert, off when the worker moves or leaves `working` (tests).
- [x] The cost of a row equals `cdamux proj cost`, per unit (tests).
- [x] The event view shows no control character and handles an agent without events (tests).
- [x] Snapshots at three sizes; `bash scripts/verify.sh` green.
