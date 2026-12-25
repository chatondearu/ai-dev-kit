---
title: "feat(cdamux): cdamux run gate-batch — integration branch, one gate, prefix bisect"
status: done
priority: P2
updated: 2026-12-20
github_issue: 756
blocked_by: [724, 720, 722]
---

## Goal

Merge several PR heads into one integration branch, run one gate, bisect by prefix on red. Slice 7 of epic #681 (row 23, risk L).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 7]] · brief: first comment of the issue

## Acceptance

- [ ] Green batch: one gate run, default branch untouched.
- [ ] Red batch with PR 2 at fault: the bisect names PR 2.
- [ ] Passes on macOS (symlinked temp dir) and Linux; `bash scripts/verify.sh` green.
