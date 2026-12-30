---
title: "feat(cdamux): a long merge runs in the background and reports once"
status: ready
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-1-merge-verify-cause]
---

## Goal

A merge no longer depends on how long an agent client lets one command run.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.2 · tier `large`

## Acceptance

- [ ] `cdamux merge` can return at once and send one result message to its caller
- [ ] A 20-minute verify ends with the right result, whatever the client
- [ ] After an interruption the merge lock is free, the PR is intact and the caller is told
- [ ] The blocking call still exists
- [ ] `bash scripts/verify.sh` green
