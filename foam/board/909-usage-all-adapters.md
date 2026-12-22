---
title: "feat(cdamux): usage events for claude, codex and factory workers"
status: done
priority: P2
updated: 2026-12-21
github_issue: 909
---

## Goal

`cdamux cost` covers every client, not only ACP (epic #678, PRD-678).

Plan: [[../archive/plans/PLAN-909-usage-all-adapters|PLAN-909]]

## Acceptance

- [ ] Print-mode claude, codex and factory runs append `usage` once per turn.
- [ ] Pane workers captured, or the limit recorded.
- [ ] `bash scripts/verify.sh` green.
