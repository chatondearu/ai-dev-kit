---
title: "fix(orch): network git fails fast instead of hanging on the HTTPS credential helper"
status: ready
priority: P2
updated: 2026-12-11
blocked_by: [worker-flow-parity]
---

## Goal

A push or fetch whose credential helper does not answer ends in bounded time with a message
that says what to fix.

Plan: [[../../plans/PLAN-git-fail-fast-network|PLAN]] · PRD: [[../../prd/PRD-worker-flow-round-2|PRD]]

## Acceptance

- [ ] With a helper that sleeps, a worker push is refused in under 20 s with a clear message
- [ ] No token appears in any output
- [ ] Harness and `cdamux worker push|fetch` network calls have a time limit
- [ ] `bash scripts/verify.sh` green
