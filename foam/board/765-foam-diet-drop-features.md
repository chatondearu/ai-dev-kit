---
title: "chore(kit): foam diet — drop foam/features (archive, scaffold, Foam tab, import-kanban), allowlist keeps refusing it"
status: done
priority: P2
updated: 2026-12-21
github_issue: 765
blocked_by: [732]
---

## Goal

Move `foam/features/` to `foam/archive/features/`, remove its consumers, keep the path refused by the merge allowlist. Slice 3 of epic #682.

Plan: [[../archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 3]] · brief: first comment of the issue

## Acceptance

- [ ] `grep -rIl "foam/features\|import-kanban"` matches only the archive, the allowlist refusal and its test, ADR and audit history.
- [ ] `cdamux merge` still refuses a PR touching `foam/features/**`; the Foam tab opens; `init.sh` scaffolds without it.
- [ ] `bash scripts/verify.sh` green.
