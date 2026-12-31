---
title: "fix(cdamux): a disk refusal says what to remove"
status: in-review
priority: P2
updated: 2026-12-31
blocked_by: [factory-1-8-collect-finished]
---

## Goal

A spawn refused for lack of space can be solved in one command.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.9 · tier `medium`

## Acceptance

- [ ] The refusal lists the five largest folders, why each is kept, and one command
- [ ] `.orch/` is excluded from git when it is created
- [ ] Worktree records are pruned on the host only. Inside a sandbox the command refuses: most
      live worktrees look missing from there
- [ ] A test shows whether a sandboxed worker can write those records; if it can, it is closed
      here or carded
- [ ] `bash scripts/verify.sh` green
