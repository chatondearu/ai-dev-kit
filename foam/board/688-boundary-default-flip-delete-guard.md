---
title: "feat(cdamux): sandbox by default, delete the text guard and --unguarded"
status: backlog
priority: P1
updated: 2026-12-18
github_issue: 688
blocked_by: [685, 686, 687, 741]
---

## Goal

Flip the default to the sandbox for every client and delete the guard code, `--unguarded` and their fixtures. Slice 4 of epic #674; closes #667 and #615.

Plan: [[../plans/PLAN-688-boundary-default-flip-delete-guard|PLAN-688]] · epic [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 4]]

## Acceptance

- [ ] Cursor, opencode and Antigravity workers run sandboxed without `--unguarded`.
- [ ] Read-only commands (`grep` with backticks, `sed` chain, `git log`) are not refused.
- [ ] `--unguarded`, `codex_guard.rs` and the `push_guard.rs` text grammar are gone; `bash scripts/verify.sh` green.
