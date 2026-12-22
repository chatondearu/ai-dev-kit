---
title: "docs(cdamux): ADR-032 and ADR-016 accepted, ADR-020 queue superseded in part, merge and queue docs, contention acceptance"
status: done
priority: P2
updated: 2026-12-21
github_issue: 732
blocked_by: [730, 731, 728]
---

## Goal

Close epic #680: contention acceptance, ADR-032 and ADR-016 accepted, ADR-020 decision 4 and 2026-12-11 amendment marked ported, ADR-002 noted as amended, `cdamux/docs/merge.md`. Slice 4 of epic #680.

Plan: [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 4]] · brief: the issue body

## Acceptance

- [ ] Contention acceptance (queued run, merge lock wait then 75, rebase then merge, allowlist hit and miss) passes.
- [ ] ADR-032 and ADR-016 `accepted`; ADR-020 queue decisions marked `superseded in part by ADR-032`; ADR-002 run-lock line annotated "amended by ADR-032".
- [ ] `cdamux/docs/merge.md` exists; `bash scripts/verify.sh` green.
