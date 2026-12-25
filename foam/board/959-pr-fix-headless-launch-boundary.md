---
title: "fix(cdamux): pr-fix and headless agents run through launch::launch (ADR-019 boundary)"
status: done
priority: P1
updated: 2026-12-23
github_issue: 959
---

## Goal

Audit finding C3 (part of #681): these two agents run without the worker boundary.

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681]] · brief: issue body

## Acceptance

- [x] Launch both pr-fix and headless through `launch::launch` (ADR-019 boundary, trust preflight, tier flags, `-p`).
- [x] A test covers that both modes get the guarded launch; `bash scripts/verify.sh` green.

Today both need `ORCH_GUARD=text`: the default sandbox guard is refused until
[[run-agents-sandbox-support]].
