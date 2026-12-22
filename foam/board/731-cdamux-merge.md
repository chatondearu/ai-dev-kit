---
title: "feat(cdamux): cdamux merge — ADR-016 allowlist gate, merge lock, refuse-when-behind and auto-rebase port"
status: done
priority: P2
updated: 2026-12-20
github_issue: 731
blocked_by: [729]
---

## Goal

`cdamux merge <repo> <n>`: the one command that writes the default branch, with `merge-lock.sh` semantics and the #718 rebase ported. Slice 3 of epic #680 (risk H, tests first).

Plan: [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 3]] · brief: the issue body

## Acceptance

- [ ] Translated `test_meta_merge`, `test_merge_lock_rebase`, `test_merge_lock_reconcile`, `test_merge_freshness` cases pass.
- [ ] Same exit code and refusal text as `merge-lock.sh` on a shared scenario table; lock held → 75.
- [ ] No review-verdict check here: `lib/meta.sh` stays the caller that gates on review until epic #681 (ADR-032 decision 7).
- [ ] `foam/features/**` never auto-merged; `bash scripts/verify.sh` green.
