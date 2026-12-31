---
title: "docs(cda-dev): review rules — provable blocks, two rounds, then a card"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-12-one-rule-one-place]
---

## Goal

Review stops looping on points nobody can prove, without weakening what it blocks.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.13 · tier `large`. The separate verifier
stays ([[../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]]).

## Acceptance

- [ ] A blocking point carries a failure scenario or a fix
- [ ] The writer reviews its own diff once
- [ ] After two rounds, a point with no data loss, no security hole and no unmet acceptance
      criterion becomes a card; the others still block (criterion: maintainer decision on PR #1132)
- [ ] The reviewer may answer "simplify?" when a design keeps producing cases
- [ ] The prompts and every text that quotes these rules say the same
- [ ] Tried on three past PRs, results in the PR text
- [ ] `bash scripts/verify.sh` green
