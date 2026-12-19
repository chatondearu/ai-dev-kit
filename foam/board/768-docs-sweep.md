---
title: "docs(kit): docs sweep — doc/ and docs/ rewritten around cdamux run, merge, task and log; cosmetic renames"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 768
blocked_by: [767]
---

## Goal

The audit §8 docs sweep in one PR, plus the cosmetic renames. Slice 6 of epic #682.

Plan: [[../plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 6]] · brief: first comment of the issue

## Acceptance

- [ ] `grep -rn "orch\.sh\|merge-lock\|orch-lock-retry\|orch-auto" doc docs` returns only a migration note.
- [ ] Every fenced command exists in `cdamux --help` (docs test); no broken relative link.
- [ ] `bash scripts/verify.sh` green.
