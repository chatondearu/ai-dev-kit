---
title: "research(host): real disk use of worktrees, builds and temp folders"
status: backlog
priority: P1
updated: 2026-12-31
---

## Goal

Know what really fills the disk before deciding on reused worktree slots (D18). Host task: a
sandboxed worker cannot see the other worktrees.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.6

## Acceptance

- [ ] A table gives the size per kind (sources, builds, temp folders) and how many registered
      worktrees still exist on disk
- [ ] It gives one cold and one warm build time of this repo
- [ ] Read-only: nothing is removed
- [ ] The note is in `foam/research/`, with no project name and no host path
