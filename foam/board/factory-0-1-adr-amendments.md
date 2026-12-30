---
title: "docs(foam): record the round 1 factory decisions in the ADRs"
status: ready
priority: P1
updated: 2026-12-31
---

## Goal

The decisions D1 to D6 accepted on 2026-12-31 are written in the ADRs they change, so no slice
contradicts an accepted ADR in silence.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.1 · tier `large`

## Acceptance

- [ ] ADR-017 amended (D2): temp folders, build folders of a finished worker even with an open
      PR, and a clean, published worktree may be removed; failures kept 7 days; one week of
      dry runs first
- [ ] ADR-028 amended (D3): until its removal the text guard only loses false refusals of
      reads and messages; no new write form
- [ ] ADR-027 accepted (D4), with the condition that ends the v1 log: its outside readers
      have moved to v2
- [ ] ADR-028 or ADR-032 amended (D6): a detected secret blocks publication and merge; only
      the maintainer waives, by fingerprint, in the host config
- [ ] Each amendment carries the date and links the plan; `foam/index.md` agrees with the
      ADR statuses
