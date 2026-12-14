---
title: "feat(cda-dev): host-wide lock for heavy verify steps (Nix build, lab, Gradle)"
status: in-progress
priority: P1
updated: 2026-12-14
github_issue: 637
---

## Goal

Agents keep coding in parallel. Only N heavy verifies run at once on the host (default 1): verify-gate, and any command marked `heavy`.

## Acceptance

- [x] `ORCH_HEAVY_SLOTS` (default 1); lock is released on crash (pid check)
- [x] Test: two fake heavy steps serialise, light steps do not
- [x] No more lab collisions between parallel gates

## Out of scope

- Editing a project's merge-gate script
- Running a project merge gate from this worker
