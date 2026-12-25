---
title: "fix(kit): orch-lock-retry drops --mode ready-pickup; orch.sh drain honours --dry-run and refuses leftover flags"
status: done
priority: P1
updated: 2026-12-22
github_issue: 958
---

## Goal

Audit findings C1 and C2 (part of #681). Urgent: blocks any cdamux rebuild.

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681]] · brief: issue body

## Acceptance

- [x] C1: drop `--mode ready-pickup` in `orch-lock-retry.sh`, as `orch.sh:32` does.
- [x] C2: `orch.sh --mode drain` handles `--dry-run` and `--help` before the `exec`, and refuses any other leftover flag.
- [x] A row for each case in `test_shim_flags.sh`; `bash scripts/verify.sh` green.
