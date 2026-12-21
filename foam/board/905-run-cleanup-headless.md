---
title: "feat(cdamux): run cleanup and run --mode headless"
status: in-progress
priority: P2
updated: 2026-12-21
github_issue: 905
---

## Goal

The two commands the `orch-cleanup.sh` and `headless.sh` shims of #760 need.

Plan: [[../plans/PLAN-905-run-cleanup-headless|PLAN-905]]

## Acceptance

- [ ] `cdamux run cleanup` matches `orch-cleanup.sh` (dry-run default, output, exit codes).
- [ ] `cdamux run --mode headless` matches `headless.sh`; `--sandbox` covered or documented.
- [ ] `bash scripts/verify.sh` green.
