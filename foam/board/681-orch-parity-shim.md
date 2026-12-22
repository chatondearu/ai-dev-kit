---
title: "epic(cdamux): orch.sh parity (review, frontier, pr-fix, watch) and shim"
status: backlog
priority: P2
updated: 2026-12-22
github_issue: 681
blocked_by: [680]
---

## Goal

Parity rows 13–18 and 22–25 of audit §7, then `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh` and `orch-auto.sh` become shims.

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681]] · PRD: [[../prd/PRD-681-orch-parity-shim|PRD-681]] · ADR: [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] (accepted)

## Acceptance

- [x] Planned through `cda-dev` intake into child issues #750–#762.
- [ ] Slices #750–#762 merged; ADR-033 accepted on #762.
- [ ] #959, #960 and #961 done; the epic stays open until then.
