---
title: "fix(cdamux): the broker accepts git settings it already neutralises"
status: ready
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-3-secrets-before-publication]
---

## Goal

A repo that declares `core.hooksPath` or `core.fsmonitor` can publish from the sandbox. The broker
already turns both off on every call, yet refuses the repo.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.4 · tier `large`

## Acceptance

- [ ] A repo with `core.hooksPath` publishes, and the trapped hook of the test never runs
- [ ] The same for `core.fsmonitor`
- [ ] Filters, includes and URL rewrites are still refused, one test each
- [ ] `bash scripts/verify.sh` green
