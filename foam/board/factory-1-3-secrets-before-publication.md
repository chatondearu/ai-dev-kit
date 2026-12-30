---
title: "feat(cdamux): stop secrets before a worker publishes them"
status: ready
priority: P1
updated: 2026-12-31
blocked_by: [factory-0-1-adr-amendments]
---

## Goal

A private key or a token of a known form never leaves the host. Decision D6: a detection blocks,
and only the maintainer waives it.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.3 · tier `large`

## Acceptance

- [ ] The broker refuses to publish a fake private key, in an intermediate commit and in the
      last one; `cdamux merge` repeats the check for the other routes
- [ ] The refusal names the file and line, never the value, also in the event log
- [ ] A waiver is a fingerprint in the host config; a repo file cannot add one
- [ ] The list of forms is short and documented as a net, not a guarantee
- [ ] No false positive on this repository's history
- [ ] `bash scripts/verify.sh` green
