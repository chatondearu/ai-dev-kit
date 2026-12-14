---
title: "chore(foam): drop the root prd/ plans/ fallback (ADR-025 end of transition)"
status: in-progress
priority: P2
updated: 2026-12-14
github_issue: 620
---

## Goal

Tooling reads PRDs and plans only from `foam/`. A root `prd/` or `plans/` is still reported, with `migrate-layout.sh` as the fix.

## Acceptance

- [x] `orch_layout_find` ignores a root `prd/` or `plans/`
- [x] `DOC_HYGIENE_ALLOW_LEGACY_LAYOUT` is gone; doc-hygiene still fails on a root `prd/` or `plans/`
- [x] `migrate-layout.sh` is unchanged
- [x] Callers and docs no longer describe a transition fallback

## Out of scope

- `migrate-layout.sh` link-rewrite fixes (issue #632)
