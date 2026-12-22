---
title: "docs(cdamux): ADR-033 accepted, end-to-end parity acceptance through cdamux and the shims, ADR-006/015/002 changes"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 762
blocked_by: [760, 950, 761, 732, 728]
---

## Goal

Close epic #681: one end-to-end acceptance through `cdamux` and the shims, ADR-033 accepted, ADR-006 amended, ADR-002 poller superseded in part. Slice 13.

Conflict order: #785 amends ADR-006 decision 1 and ADR-033 decision 1 first (missing or stale verdict = `error`, not `changes_requested`); keep that wording when this card accepts ADR-033 and amends ADR-006.

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 13]] · brief: first comment of the issue

## Acceptance

- [ ] The acceptance run passes on macOS and Linux fixtures, through `cdamux` and through the shims.
- [ ] ADR-033 `accepted`; ADR-006 amended; ADR-002 superseded in part; indexes updated.
- [ ] The #681 card is `done`; `bash scripts/verify.sh` green.
