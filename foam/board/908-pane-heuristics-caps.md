---
title: "fix(cdamux): pane heuristics only for clients with neither hooks nor a stream"
status: done
priority: P2
updated: 2026-12-21
github_issue: 908
---

## Goal

ADR-030 decision 5 (epic #678).

Plan: [[../archive/plans/PLAN-908-pane-heuristics-caps|PLAN-908]]

## Acceptance

- [ ] Heuristics run only for clients whose capabilities report neither hooks nor a stream.
- [ ] Cursor still reaches `needs_input`.
- [ ] `bash scripts/verify.sh` green.
