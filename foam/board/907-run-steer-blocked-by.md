---
title: "fix(cdamux): cdamux run reads .steer files and gates a direct --issue on Blocked by"
status: done
priority: P2
updated: 2026-12-21
github_issue: 907
---

## Goal

Wire the ported steer shim and blocker gate into `cdamux run`.

Plan: [[../archive/plans/PLAN-907-run-steer-blocked-by|PLAN-907]]

## Acceptance

- [x] A `.steer` file relaunches once; a second stops the run with rc 4.
- [x] An open blocker on `--issue N` starts no worker and exits 1.
- [x] `bash scripts/verify.sh` green.
