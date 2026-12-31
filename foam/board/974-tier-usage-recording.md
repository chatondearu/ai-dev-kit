---
title: "feat(cdamux): record usage per role and tier (tier policy slice 1)"
status: in-review
priority: P1
updated: 2026-12-31
github_issue: 974
---

## Goal

Usage events carry role, tier and resolved model, and `cdamux proj cost` groups by role and tier. Part of #973.

Study: [[../research/tier-policy-2026-12|tier policy]] § e · brief: issue body

Also slice 0.2 of the [[../plans/PLAN-factory-throughput|factory plan]] (tier `large`): the first
line below comes from it.

## Acceptance

- [ ] A sandboxed worker, a `pr-fix` run and a headless run each leave a non-zero usage with
      role and tier; a client that reports nothing shows as `unknown`, never as zero.
- [ ] After 10 real slices, `cdamux proj cost` shows non-zero input, cached and output per role.
- [ ] A short baseline note in `foam/research/`.
