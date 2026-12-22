---
title: "feat(cdamux): steer as a task.steer event consumed by the run loop, .steer file shim"
status: done
priority: P2
updated: 2026-12-20
github_issue: 726
blocked_by: [724]
---

## Goal

`task.steer` consumed by the loop at the same point as today; the `.steer` file stays through a watcher. Slice 7 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 7]] · brief: the issue body

## Acceptance

- [ ] Steer during implement relaunches once, same tier, with the correction; `consumed_by` set.
- [ ] Steer during verify is dropped; a second steer stops the run (`steered twice; parent decides`, rc 4), like `lib/graph.sh`.
- [ ] A `.orch/run/<wid>.steer` file becomes one `task.steer` event; `bash scripts/verify.sh` green.
