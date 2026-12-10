---
title: "docs(cda-orchestrator): maintainer one-liners, from-wip, kill --force, msg escalated"
status: in-progress
priority: P2
updated: 2026-12-10
blocked_by: [worker-wip-handoff]
---

## Goal

The orchestrator skill hands the maintainer `git -C <abs path>` one-liners and knows how
to use `--from-wip`, `worker kill --force` and `msg escalated`.

Plan: [[../../plans/PLAN-orch-wip-rules-skill|PLAN]] · PRD: [[../../prd/PRD-worker-writer-flow-unattended|PRD]]

Blocked by [[worker-wip-handoff]] (flag and command names).

## Acceptance

- [ ] The four rules are in the skill and every command named exists in the CLI help
