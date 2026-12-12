---
title: "refactor(skills): merge design skills into a cda-design router"
status: in-progress
priority: P1
updated: 2026-12-13
---

## Goal

One `cda-design` listing entry; bold, taste, brand and audit bodies load on demand.

Plan: [[../../plans/PLAN-design-router-merge|PLAN]] · PRD: [[../../prd/PRD-skill-routing|PRD]]

## Acceptance

- [ ] `skills/design/cda-design/SKILL.md` routes to `modes/{bold,taste,brand,audit}.md`; no nested `SKILL.md`
- [ ] Mode bodies moved verbatim; `brands/` kept under `cda-design/`
- [ ] Old dirs removed; no `cda-design-(bold|taste|md|audit)` reference outside archives
- [ ] `cda-design-loop` untouched
- [ ] `bash scripts/verify.sh` green
