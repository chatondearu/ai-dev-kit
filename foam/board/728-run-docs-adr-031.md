---
title: "docs(cdamux): ADR-031 accepted, cdamux run docs and end-to-end acceptance"
status: done
priority: P2
updated: 2026-12-20
github_issue: 728
blocked_by: [722, 724, 726, 727, 880]
---

## Goal

Close epic #679: end-to-end acceptance, ADR-031 accepted, ADR-020 superseded in part (decision 3 and silence amendments; decision 5 heartbeat ported in #724; decision 4 in epic #680) and ADR-024 §6 channel superseded, `cdamux/docs/run.md`. Slice 9 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 9]] · brief: the issue body

## Acceptance

- [ ] End-to-end test passes on a clean `CDAMUX_HOME`; the log's fold equals the run caches.
- [ ] ADR-031 `accepted`; ADR-020 marked `superseded in part by ADR-031 and ADR-032` with a per-decision table (nothing left without an owner); ADR-024 §6 channel marked superseded.
- [ ] `cdamux/docs/run.md` exists; `bash scripts/verify.sh` green.
