---
title: "fix(cdamux): verify after rebase reports the true cause"
status: ready
priority: P1
updated: 2026-12-31
blocked_by: [factory-0-7-merge-reads-ci]
---

## Goal

A merge refused by verify says what really happened. Today every error becomes "verify failed",
with a log that may not exist, and the command can be guessed from prose or changed by the PR.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.1 · tier `large`

## Acceptance

- [ ] Three distinct outcomes, one test each: verify failed, time limit reached, no command
      declared
- [ ] The command is declared, never guessed from prose, and is printed before it runs
- [ ] It is read on the base branch: a PR that changes it is verified with the old one
- [ ] A repo without a declared command gets the exact line to add; it is a warning for one
      release, then a refusal
- [ ] A log named in a message exists and belongs to that PR
- [ ] `bash scripts/verify.sh` green
