---
title: "docs(cda-orchestrator): maintainer one-liners, from-wip, kill --force, msg escalated"
status: in-review
priority: P2
updated: 2026-12-23
blocked_by: [worker-wip-handoff]
---

**Triage 2026-12-23 — valid, PR #553 open since 2026-12-14.** The skill on the default
branch names `msg escalated` only. Before merging: rebase, and state that `--from-wip`
needs `--guard=text` (`worker.rs`).

## Goal

The orchestrator skill hands the maintainer `git -C <abs path>` one-liners and knows how
to use `--from-wip`, `worker kill --force` and `msg escalated`.

Plan: [[../plans/PLAN-orch-wip-rules-skill|PLAN]] · PRD: [[../prd/PRD-worker-writer-flow-unattended|PRD]]

Blocked by [[worker-wip-handoff]] (flag and command names).

## Acceptance

- [ ] The four rules are in the skill and every command named exists in the CLI help
