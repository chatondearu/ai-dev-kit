---
title: "fix(orch): a foam card is the brief when there is no GitHub issue"
status: in-progress
priority: P1
updated: 2026-12-11
blocked_by: [worker-flow-parity]
---

## Goal

`orch.sh --issue <slug>` runs a foam-only card that has no plan, using the card as the brief.

Plan: [[../../plans/PLAN-orch-foam-card-brief-resolve|PLAN]] · PRD: [[../../prd/PRD-worker-flow-round-2|PRD]]

## Acceptance

- [ ] A `ready` card with `## Acceptance` and no plan gets a worker, with no `gh` issue call
- [ ] A card without `## Acceptance` is blocked with a message naming the accepted sources
- [ ] A numeric issue with an agent brief behaves as today
- [ ] `bash scripts/verify.sh` green
