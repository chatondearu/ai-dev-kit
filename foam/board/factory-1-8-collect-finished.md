---
title: "feat(cdamux): collect temp folders, builds and worktrees of finished workers"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [factory-0-1-adr-amendments]
---

## Goal

Finished work stops filling the disk. Decision D2.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.8 · tier `large`

## Acceptance

- [ ] Collected: temp folders of ended sessions; ignored build folders of a finished worker,
      even with an open PR; the whole worktree when it is clean and fully published
- [ ] Never touched, one test each: a dirty tree, unpublished commits, a live or resumable
      worker, a worktree made by hand
- [ ] A failed worker's worktree is kept 7 days
- [ ] The first week only lists what it would remove, with sizes; one setting turns it all off
- [ ] Runs on the host only, and follows no symlink
- [ ] `bash scripts/verify.sh` green
