---
title: "feat(cdamux): a long merge runs in the background and reports once"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-1-merge-verify-cause]
---

## Goal

A merge no longer depends on how long an agent client lets one command run.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.2 · tier `large`

## Acceptance

- [x] `cdamux merge` can return at once and send one result message to its caller
- [x] A 20-minute verify ends with the right result, whatever the client
- [x] After an interruption the merge lock is free, the PR is intact and the caller is told
- [x] The blocking call still exists
- [x] `bash scripts/verify.sh` green

## Notes

- `cdamux merge --background`, see [merge.md](../../cdamux/docs/merge.md#background-merge).
- The 20-minute case is an ignored test, run once on Linux (1202 s); it uses no agent client.
- Limits: no message when the detached process itself is killed or the machine stops (the lock
  is still freed). A client sandbox that destroys every process when a command returns needs the
  blocking call.
