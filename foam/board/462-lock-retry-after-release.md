---
title: "fix(orch): retry exit 75 only after the repo lock is released"
status: in-progress
priority: P1
updated: 2026-12-03
github_issue: 462
---

## Goal

On exit 75, report `lock held by run <id>`, wait until `.orch/orch.lock` is released, then run the same `orch.sh` once.

## Acceptance

- [ ] The second start happens only after the flock is released
- [ ] A second 75 does not start a third run
- [ ] No worker spawn while the lock is held
- [ ] Plan: `plans/PLAN-462-lock-retry-after-release.md`
