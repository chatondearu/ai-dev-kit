---
title: "fix(cdamux): pr-fix and headless agents run through launch::launch (ADR-019 boundary)"
status: backlog
priority: P1
updated: 2026-12-22
github_issue: 959
---

## Goal

Audit finding C3 (part of #681): these two agents run without the worker boundary.

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681]] · brief: issue body

## Acceptance

- [ ] Launch both pr-fix and headless through `launch::launch` (ADR-019 boundary, trust preflight, tier flags, `-p`).
- [ ] A test covers that both modes get the guarded launch; `bash scripts/verify.sh` green.
