---
title: "fix(orch): network git fails fast instead of hanging on the HTTPS credential helper"
status: ready
priority: P2
updated: 2026-12-23
blocked_by: [worker-flow-parity]
---

**Triage 2026-12-23 — valid, narrower, unblocked.** `GIT_TERMINAL_PROMPT=0` is set and the
spawn-time fetch is bounded (`worktree.rs`). `worker push|fetch` (`worker_git.rs`) still has
no time limit. The bash-harness part is moot (#767); check `cdamux run` / `merge` network
calls instead.

## Goal

A push or fetch whose credential helper does not answer ends in bounded time with a message
that says what to fix.

Plan: [[../plans/PLAN-git-fail-fast-network|PLAN]] · PRD: [[../prd/PRD-worker-flow-round-2|PRD]]

## Acceptance

- [ ] With a helper that sleeps, a worker push is refused in under 20 s with a clear message
- [ ] No token appears in any output
- [ ] Harness and `cdamux worker push|fetch` network calls have a time limit
- [ ] `bash scripts/verify.sh` green
