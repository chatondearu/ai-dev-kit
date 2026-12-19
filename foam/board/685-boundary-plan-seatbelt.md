---
title: "feat(cdamux): BoundaryPlan and Seatbelt profile for every client (--guard=text stays default)"
status: in-progress
priority: P1
updated: 2026-12-19
github_issue: 685
---

## Goal

One client-agnostic `BoundaryPlan` rendered to a Seatbelt profile and applied to every client at spawn behind `--guard=sandbox`; the text guard stays default. Slice 1 of epic #674.

Plan: [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 1]] · fast lane brief: the issue body

## Acceptance

- [ ] One renderer test per client asserts the profile text (write set, network).
- [ ] On macOS with `--guard=sandbox`, each client fails a write outside the worktree and a network call outside the broker.
- [ ] Without the flag, spawn and the text guard are unchanged; `bash scripts/verify.sh` green.
