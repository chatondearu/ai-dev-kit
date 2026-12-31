---
title: "feat(cdamux): four weekly factory measures and a frozen baseline"
status: in-review
priority: P1
updated: 2026-12-31
---

## Goal

One command gives the four measures that decide whether the factory plan goes on after phase 1.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.3 · tier `large`. The cost measure
needs [[974-tier-usage-recording]]; the other three do not.

## Acceptance

- [ ] A read-only command prints, since a date: merged PRs per week, human interventions per
      PR, cost per merged PR in the raw unit, and ready-to-merged delay (median and p90)
- [ ] It also prints review rounds per PR, findings accepted and rejected, and diff size
- [ ] What cannot be measured shows as `unknown`, never as zero
- [ ] A baseline is committed in `foam/research/`, gaps included, with no project name
- [ ] A weekly snapshot survives the 30-day retention of the event log
- [ ] `bash scripts/verify.sh` green
