---
title: "chore(cdamux): purge fixture state and make tests hermetic"
status: ready
priority: P1
updated: 2026-12-18
github_issue: 675
---

## Goal

The live `$CDAMUX_HOME` holds no test fixture and tests never write to it again.

PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · fast lane (this card is the contract)

## Acceptance

- [ ] `cargo test` run twice leaves `$CDAMUX_HOME` byte-identical (sentinel home).
- [ ] One `TempHome` helper; no private `with_temp_home` copy remains.
- [ ] The purge lists what it deletes first and removes only fixture-marked records (158 agents, 783 runs).
- [ ] `bash scripts/verify.sh` green.
