---
title: "fix(cdamux): report why a run agent did not start instead of exit 127"
status: in-review
priority: P1
updated: 2026-12-23
github_issue: 1033
---

## Goal

When a run agent cannot start, `cdamux run` reports why, not only `infra: agent exited 127`.

## Evidence

Field report 2026-12-22, checked on main at 6f03eada (read from code). Paths are under `cdamux/crates/cdamux-core/src/`.

- `launch.rs` (`compose`) refuses the default guard with a clear text naming `ORCH_GUARD=text`.
- `run_issue_host.rs` (`launch_role`, `agent`) and `run_agent.rs` print it on stderr and return 127.
- `run_loop.rs` ends with `infra: agent exited 127`; the task, the summary and the parent notice carry only that.

Out of scope: the sandbox support itself ([[run-agents-sandbox-support]]).

## Acceptance

- [x] A launch refusal ends the run with its reason in the blocked reason, the `task.update` event and the parent notice.
- [x] A guard setting that can never launch is refused before a worktree is created or a card is claimed.
- [x] A real exit 127 of a started agent still reads `agent exited 127`.
- [ ] One test per case; `bash scripts/verify.sh` green. (Tests written; verify red on a flaky steer test, fix in progress elsewhere.)
