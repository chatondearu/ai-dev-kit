---
title: "refactor(cdamux): worker boundary and setup refusal go through the adapter, GUARDED_CLIENTS deleted"
status: done
priority: P2
updated: 2026-12-20
github_issue: 697
blocked_by: [688, 695]
---

## Goal

The remaining client `match` sites of `worker.rs` call the adapter; `GUARDED_CLIENTS` is gone. Slice 3 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 3]] · fast lane brief: the issue comment

## Acceptance

- [ ] `GUARDED_CLIENTS` no longer exists; `worker.rs` has no `match` on a client name.
- [ ] Spawn commands and refusal messages are byte-identical to before.
- [ ] `bash scripts/verify.sh` green.
