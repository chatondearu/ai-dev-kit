---
title: "feat(cdamux): client-agnostic effect-based worker sandbox, text guard off"
status: ready
priority: P1
updated: 2026-12-18
github_issue: 674
---

## Goal

Every client runs inside the same cdamux sandbox; the command-text guard and `--unguarded` are removed.

Plan: [[../plans/PLAN-674-effect-based-boundary|PLAN-674]] · PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · ADR-028 · related #667, #615

## Acceptance

- [ ] Cursor, opencode and Antigravity workers run sandboxed without `--unguarded`.
- [ ] Read-only commands (`grep` with backticks, `sed` chains, `git log`) are not refused.
- [ ] A write outside the worktree or a network call outside the broker fails at the sandbox, for each client.
- [ ] Text-guard grammar and its fixtures are gone; `bash scripts/verify.sh` green.
