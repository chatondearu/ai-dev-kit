---
title: "chore(skills): mark deliberate-only skills user-invocable only"
status: in-review
priority: P2
updated: 2026-12-13
---

## Goal

Six skills the owner always starts on purpose leave the model's listing.

Plan: [[../../plans/PLAN-skill-user-only-frontmatter|PLAN]] · PRD: [[../../prd/PRD-skill-routing|PRD]]

## Acceptance

- [ ] `disable-model-invocation: true` on cda-floorplan, cda-kiss-audit, cda-standards, cda-explore, cda-standing, cda-unstuck
- [ ] Frontmatter only; no body change
- [ ] `bash scripts/verify.sh` green
