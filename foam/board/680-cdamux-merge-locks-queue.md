---
title: "epic(cdamux): cdamux merge, run lock and job queue"
status: done
priority: P2
updated: 2026-12-22
github_issue: 680
blocked_by: [679]
---

## Goal

`cdamux merge` with merge-lock semantics, run lock (exit 75), job queue and drain (audit §7 rows 19–21); accepts ADR-016. #717 / PR #718 (merge-lock auto-rebase) is merged in bash and counts as done: ported inside slice #731, not re-planned.

## Acceptance

- [x] Planned 2026-12-19 into slices #729, #730, #731, #732: [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680]] · [[../archive/prd/PRD-680-cdamux-merge-locks-queue|PRD-680]] · ADR-032 (accepted 2026-12-21).
- [x] Slices #729, #730, #731 merged; #732 (acceptance, ADR-032 and ADR-016 accepted, docs) in review.
- [ ] #732 merged; epic closed by the maintainer.
