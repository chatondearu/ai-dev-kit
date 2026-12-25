---
title: "refactor(kit): orch.sh becomes a flag-mapping shim over cdamux run"
status: done
priority: P2
updated: 2026-12-22
github_issue: 950
blocked_by: [760]
---

## Goal

Remaining part of #760 (Slice 11 of epic #681): `orch.sh` (1174 lines) becomes a flag-mapping shim over `cdamux run`. #948 covers the other scripts.

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 11]] · [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] decision 8 · brief: issue body

**Warning:** `orch.sh` closes the issue when a partial "Part of #N" PR merges (bit #724). Earlier PRs say `Refs #950`; only the PR that completes the whole shim uses `Closes #950`.

Scope: modes ready-pickup (`--issue`), pr-fix, graph-plan (tasks one at a time, no integrator agent), headless where reachable. Heartbeat and steer (`.steer` -> `task.steer`) already live in `cdamux run`; the shim only maps. `--sandbox` refused with exit 2 (ADR-033).

## Acceptance

- [ ] Every `orch.sh` invocation found by grep in `skills/`, `doc/`, `docs/`, `cdamux/prompts/`, `scripts/` maps to a `cdamux run` argv in the flag table test.
- [ ] Same exit code through the shim and through `cdamux` for a shared scenario; without `cdamux` the shim exits 2.
- [ ] `orch.sh` under 40 lines; `bash scripts/verify.sh` green.
