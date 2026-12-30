---
title: "fix(cdamux): pr-fix says what stopped it"
status: ready
priority: P1
updated: 2026-12-31
---

## Goal

A `pr-fix` run that does nothing names the cause. It takes items 1 and 2 of
[[orch-prfix-and-guard-gaps]] (uncommitted fix, stopped rebase); their acceptance lives there.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.5 · tier `medium`

## Acceptance

- [ ] Items 1 and 2 of [[orch-prfix-and-guard-gaps]] pass on the Rust `cdamux run`, or are
      shown to be already fixed
- [ ] A refused command and an empty prompt each give their own reason and a failing exit code
- [ ] "The agent changed nothing" never appears without a reason
- [ ] `bash scripts/verify.sh` green
