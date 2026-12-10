---
title: "feat(cdamux): spawn --from-wip, kill --force on blocked, msg escalated"
status: in-progress
priority: P1
updated: 2026-12-10
---

## Goal

Hand uncommitted work to a worker without touching the maintainer checkout, kill a
blocked worker on the maintainer's order, and stop the 15-min alert once an ask is
escalated.

Plan: [[../../plans/PLAN-worker-wip-handoff-cdamux|PLAN]] · PRD: [[../../prd/PRD-worker-writer-flow-unattended|PRD]]

Run after [[worker-writer-flow]] when possible: it needs its `git apply` rule and both
touch the spawn path.

## Acceptance

- [ ] `--from-wip` reproduces tracked and untracked changes in the worker worktree,
      leaves the maintainer checkout unchanged and prints a `git -C` cleanup line
- [ ] `worker kill --force` kills a blocked worker, still refuses a working one
- [ ] `msg escalated <id>` suppresses the blocked `error` for that ask
- [ ] One test per feature
