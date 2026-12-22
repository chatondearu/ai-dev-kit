---
title: "epic(cdamux): cdamux run core — port the orch.sh worker loop"
status: done
priority: P2
updated: 2026-12-21
github_issue: 679
blocked_by: []
---

## Goal

`cdamux run --repo R --issue N` runs one issue end to end (audit §7 rows 5–12).

## Acceptance

- [x] Planned 2026-12-19 into slices #720–#728 in dependency order #721, #720, #722, #723, #724, #725, #726, #727, #728: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679]] · [[../archive/prd/PRD-679-cdamux-run-core|PRD-679]] · ADR-031 (proposed).
- [x] Slices #720–#727 and #880 merged; #728 (end-to-end acceptance, ADR-031 accepted, `cdamux/docs/run.md`) in review.
- [ ] #728 merged; epic closed by the maintainer.
