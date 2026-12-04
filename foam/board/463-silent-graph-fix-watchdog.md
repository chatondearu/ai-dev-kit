---
title: "fix(orch): block a silent graph-fix after a time bound"
status: in-review
priority: P0
updated: 2026-12-04
github_issue: 463
blocked_by: [461]
---

## Goal

No pane or log progress during `graph fix` or `graph implement` for `ORCH_SILENT_GRAPH_SECS` (default 900) reports to the parent and marks the issue `blocked`.

## Acceptance

- [x] Silence past the bound sends one `kind=report` and skips the next fix hop
- [x] A growing log does not trip the watchdog
- [x] Plan: `plans/PLAN-463-silent-graph-fix-watchdog.md`
