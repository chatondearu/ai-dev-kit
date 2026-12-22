---
title: "fix(cdamux): wire steer and watchdog into cdamux run, ignore a stale merged PR on rerun"
status: done
priority: P1
updated: 2026-12-20
github_issue: 880
blocked_by: []
---

## Goal

`run_steer` and `watchdog::watch_agent` exist but `cdamux run` never calls them: `launch::launch` blocks until the agent ends, so `silent` is always `None`, rc 6/7 are unreachable and a hung agent runs forever. Also: run's `pr()` takes the first OPEN or MERGED PR of `feat/N-issue-N`, so a stale merged partial PR ends a rerun as "merged by maintainer" with no work. Follow-up to epic #679, found in the #874 review.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slices 7-8]] · brief: first comment of the issue

## Acceptance

- [ ] A fully silent stub agent run through `cdamux run` is stopped at the threshold: class `silent`, rc 6, next hop skipped.
- [ ] A steer written during the run is consumed once; a second steer stops with rc 4.
- [ ] A rerun with a stale MERGED PR on the branch and no new commits does not end as "merged by maintainer"; it opens a new PR or fails loudly.
- [ ] `bash scripts/verify.sh` green.
