---
title: "Token savings: orch default tier, orchestrator delegation and compaction"
status: in-progress
priority: P1
updated: 2026-12-16
github_issue: 662
---

## Goal

Cut the tokens spent by orch workers and long-lived orchestrators.

## Acceptance

- [x] `orch.sh` without a tier runs claude workers with `--model sonnet --effort medium` (test)
- [x] `cda-orchestrator` states the delegation and compaction rules
- [x] Compaction findings recorded in `doc/orchestration.md`
- [x] `bash scripts/verify.sh` passes

## Out of scope

- `tiers.tsv` mapping, ADR-024 escalation, output-side savings
