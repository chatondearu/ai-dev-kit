---
title: "feat(cdamux): foam diet — board reconcile archives finished plans and their PRD"
status: done
priority: P2
updated: 2026-12-22
github_issue: 766
blocked_by: [759, 764]
---

## Goal

A plan whose cards are all `done` moves, with its PRD, to `foam/archive/` in the reconcile commit. Slice 4 of epic #682.

Plan: [[../archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 4]] · brief: first comment of the issue

## Acceptance

- [ ] Fixture with a finished, a partial and a missing-card plan: only the first archives, links rewritten, second run a no-op.
- [ ] `--dry-run` changes nothing; `--no-archive` skips; no broken link after the one-off run.
- [ ] `bash scripts/verify.sh` green.
