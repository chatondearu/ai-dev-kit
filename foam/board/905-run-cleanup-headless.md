---
title: "feat(cdamux): run cleanup and run --mode headless"
status: done
priority: P2
updated: 2026-12-22
github_issue: 905
---

## Goal

The two commands the `orch-cleanup.sh` and `headless.sh` shims of #760 need.

Plan: [[../archive/plans/PLAN-905-run-cleanup-headless|PLAN-905]]

## Acceptance

- [ ] `cdamux run cleanup` matches `orch-cleanup.sh` (dry-run default, output, exit codes).
- [ ] `cdamux run --mode headless` matches `headless.sh`; `--sandbox` covered or documented.
- [ ] `bash scripts/verify.sh` green.
