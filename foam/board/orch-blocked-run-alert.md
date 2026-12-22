---
title: "fix(orch): a finished run leaves no blocked worker (no stale 15-min alert)"
status: backlog
priority: P2
updated: 2026-12-23
---

**Triage 2026-12-23 — obsolete.** The blocked worker record came from the bash harness
(`lib/cdamux_state.sh`, `lib/graph.sh`), which `orch.sh` no longer calls and #767 deletes.
`cdamux run` records a task (`run_issue.rs`), not a `role=worker` agent, so
`alert_long_blocked` has nothing to alert on. Read from code, not reproduced.

## Goal

When an `orch.sh` run ends, its blocked workers stop being `blocked` in the
cdamux registry, so no "its ask is unanswered" alert fires for a run nobody can
answer.

Plan: [[../plans/PLAN-orch-blocked-run-alert-finalize|PLAN]]

## Problem

Seen on 2026-12-11 with workers `orch-wip-rules` (PR #553) and
`worker-flow-parity` (PR #563, run `20261211T103134Z`): the run had ended, the
worker record stayed `blocked`, the orchestrator got the alert, and had to run
`cdamux worker kill <name> --force`.

- `orch_progress_set <id> blocked` publishes the worker record with status
  `blocked` (`lib/cdamux_state.sh`, `orch_cdamux_publish_worker`) and sends the
  parent one `kind=error`.
- `orch_graph_finish` (`lib/graph.sh`) records `status` and `ended_at` on the
  run only. Worker records are left as they were.
- `alert_long_blocked` (`cdamux-core/src/restore.rs`) alerts on any
  `role=worker`, `status=blocked` record with a parent after 15 min. It does not
  look at the run, and an orch worker has no `ask` and no process to answer.

The report says the alert came back every 15 min. The code sends it once per
blocked episode, and the `worker-flow-parity` record shows an alert about 15 min
after it blocked, then the kill 4 s later. Repetition was not reproduced.

## Acceptance

- [ ] A finished run with a blocked worker sends the parent one `kind=error` for
      that worker, and no 15-min alert afterwards
- [ ] The worker record ends with status `error`; `phase` and `message` keep the
      blocked reason
- [ ] A shell test covers both
