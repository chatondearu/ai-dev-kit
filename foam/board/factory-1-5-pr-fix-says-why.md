---
title: "fix(cdamux): pr-fix says what stopped it"
status: in-review
priority: P1
updated: 2026-12-31
---

## Goal

A `pr-fix` run that does nothing names the cause. It takes items 1 and 2 of
[[orch-prfix-and-guard-gaps]] (uncommitted fix, stopped rebase); their acceptance lives there.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.5 · tier `medium`

## Acceptance

- [x] Items 1 and 2 of [[orch-prfix-and-guard-gaps]] pass on the Rust `cdamux run`, or are
      shown to be already fixed
- [x] A refused command and an empty prompt each give their own reason and a failing exit code
- [x] "The agent changed nothing" never appears without a reason
- [x] `bash scripts/verify.sh` green

## Notes

- Neither item was already fixed. cdamux does not commit for the agent: a dirty tree fails the
  run and names the paths, so what is verified is what is committed.
- Item 1 is read that way: the edit reaches `HEAD` only if the agent commits it, else the
  verifier does not start. "PR branch tip" is the local branch; orch pushes after verify.
- A refused command reaches the report through `.orch/pr-fix-blocked.md`, which any client can
  write; without it the message ends with the agent's last output.
