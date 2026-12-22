---
title: "fix(cdamux): steer and Blocked by parity for pr-fix, ship-fix and drained jobs"
status: in-progress
priority: P2
updated: 2026-12-22
github_issue: 918
blocked_by: [907]
---

## Goal

Close the parity gaps left by #907 before the shims of #760. Brief: the issue body.

## Acceptance

- [ ] A `.steer` file is honoured during a pr-fix agent run and a ship-fix hop (one relaunch, rc 4 on the second).
- [ ] With `GH_REPO` unset, a drained job with an open blocker starts no worker (`ORCH_FRONTIER=0` disables).
- [ ] The direct-run hold message uses `held_phrase`, its comment is accurate, and an unreachable blocker hold has a test.
- [ ] `bash scripts/verify.sh` green.
