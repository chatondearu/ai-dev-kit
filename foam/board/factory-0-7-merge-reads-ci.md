---
title: "fix(cdamux): merge always reads CI, also when the PR is up to date"
status: in-progress
priority: P0
updated: 2026-12-31
---

## Goal

`cdamux merge` never lands a PR whose checks are not green. Today it reads them only after its own
rebase, so an up-to-date PR lands with red CI, against
[[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]]. Read in the code, not reproduced.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.7 · tier `large`

## Acceptance

- [ ] An up-to-date PR with red or pending checks is refused, one test each
- [ ] A PR without checks is refused, unless the repo opts in with `allow-no-checks`
- [ ] The docs filter that skips verify no longer takes every `.md`: skills, prompts and
      `AGENTS.md` are verified, one test each
- [ ] `cdamux/docs/merge.md` describes the behaviour and what is now refused
- [ ] `bash scripts/verify.sh` green
