---
title: "fix(cdamux): verify after rebase reports the true cause"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [factory-0-7-merge-reads-ci]
---

## Goal

A merge refused by verify says what really happened. Today every error becomes "verify failed",
with a log that may not exist, and the command can be guessed from prose or changed by the PR.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.1 · tier `large`

## Acceptance

- [x] Three distinct outcomes, one test each: verify failed, time limit reached, no command
      declared
- [x] The command is declared, never guessed from prose, and is printed before it runs
- [x] It is read on the base branch: a PR that changes it is verified with the old one
- [x] A repo without a declared command gets the exact line to add; it is a warning for one
      release, then a refusal
- [x] A log named in a message exists and belongs to that PR
- [x] `bash scripts/verify.sh` green

## Notes

- "Warning for one release" covers a command detected from the base files. A repo with nothing
  to detect (or only a command quoted in prose) is refused now, as "no command declared".
- Next release: drop the detected command in `declared_verify` (`merge.rs`).
