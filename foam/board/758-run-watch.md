---
title: "feat(cdamux): cdamux run --watch — Ready pickup tick under the global orchestrator, replaces orch-auto"
status: done
priority: P2
updated: 2026-12-21
github_issue: 758
blocked_by: [752, 753, 757, 730]
---

## Goal

A watch tick lists Ready work on the frontier with a resolvable spec, starts up to the cap, drains the queue; no daemon. Slice 9 of epic #681 (row 24, risk L).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 9]] · brief: first comment of the issue

## Acceptance

- [ ] Five-card fixture with cap 2: the two eligible cards start in priority order; every other card has a reported reason.
- [ ] Two concurrent ticks start each issue once; `--once --dry-run` spawns nothing.
- [ ] `bash scripts/verify.sh` green; no `orch.sh` or `lib/*.sh` modified.
