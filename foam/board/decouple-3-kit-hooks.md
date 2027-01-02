---
title: "refactor(kit): the kit installs without the cdamux tree"
status: backlog
priority: P1
updated: 2027-01-02
blocked_by: [decouple-1-neutral-parent-protocol, decouple-2-cdamux-skills]
---

## Goal

The kiss hooks no longer require a crate of `cdamux/`: behaviour hooks belong to the kit,
guards and status to cdamux.

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 3

## Acceptance

- [ ] A test installs the kit in a temporary `HOME` with no `cdamux/` tree and the kiss
      hooks work
- [ ] Worker guards behave as before
- [ ] `bash scripts/verify.sh` green
