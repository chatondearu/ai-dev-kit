---
title: "fix(foam): migrate-layout.sh allowed for guarded workers + link-rewrite bugs"
status: in-progress
priority: P1
updated: 2026-12-14
github_issue: 632
---

## Goal

A guarded worker can run the installed `migrate-layout.sh` on its own worktree, and the ADR-025 link rewrites from the 2026-12-13/14 migrations hold.

## Acceptance

- [ ] `migrate-layout.sh <worktree> [--dry-run]` is a kit form; nothing broader
- [ ] Tree entries under `foam/` are not prefixed twice
- [ ] Unresolved `../foam/…` wikilinks are retargeted
- [ ] Table padding survives a rewritten link
- [ ] Safe markdown links outside the old allowlist are rewritten

## Out of scope

- Removing the root `prd/` / `plans/` fallback (ADR-025 follow-up)
- Rewriting non-markdown files
