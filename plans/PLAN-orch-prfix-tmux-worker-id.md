# PLAN — orch: give the pr-fix run a worker id

- **Status**: draft
- **PRD**: none (bug fix)
- **Card**: [[../foam/board/orch-prfix-tmux|orch-prfix-tmux]]
- **Date**: 2026-12-11

## Summary

Set `ORCH_WORKER_ID=pr-<N>` in the pr-fix branch of `orch.sh`, and give that
worker a final status. The tmux launcher and the cdamux registration then work
as they do for ready-pickup.

## Cause

| Where | What |
| ----- | ---- |
| `lib/agents.sh`, `orch_agent_run` | tmux only if `ORCH_WORKER_ID` is non-empty and `orch_tmux_on`; the cdamux agent id and record need the id too |
| `lib/graph.sh`, `orch_graph_watch_agent` and `orch_graph_worker` | same condition for the launcher and for every `orch_progress_set` |
| `orch.sh`, `orch_ready_pickup_one` | exports `ORCH_WORKER_ID` and passes it in `worker_env` |
| `orch.sh`, `pr-fix)` | sets only `ORCH_WT` and `ORCH_ROLE=pr-fix` |

Same cause for the roles inside a pr-fix run: verifier
(`orch_graph_verifier_pass`), reviewer (`orch_review_run`) and the review fix
iteration. In ready-pickup they already inherit the id and use tmux.

The integrator also runs headless, but on purpose (`ORCH_WORKER_ID=""` in
`orch_graph_integrator_run`).

The `99.status` file seen in the PR worktree uses the worker id of
`test_pr_merged_midrun.sh`, so it likely came from the verify step, not from the
pr-fix worker.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §1 | tmux workers by default; headless for tests (and `--sandbox`) |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §5 | one parent message per worker terminal state |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | without cdamux or tmux on PATH the run still works |

## Scope

### In scope

`skills/core/cda-dev/scripts/orch.sh`, `lib/cdamux_state.sh` (worktree path),
one test.

### Out of scope

- Integrator and `headless.sh` launchers.
- Dropping the `ORCH_WORKER_ID` condition in `orch_agent_run`: the session name,
  log and record are all keyed by that id.
- PR links on the pr-fix record (`orch_cdamux_publish_links` needs an issue
  number).

## Tasks

- [ ] `orch.sh` `pr-fix)`: before `orch_resolve_agent pr-fix`, export
      `ORCH_WORKER_ID="pr-$num"` and `ORCH_PROGRESS_IDS="pr-$num"`. Keep it after
      the early "nothing to fix" check, so a skipped run registers no worker
- [ ] After `orch_graph_init`, `orch_progress_set "pr-$num" pending …` (this
      also overwrites the status left by an earlier run on the same PR), and pass
      the id to `orch_heartbeat_start` instead of `""`
- [ ] Final status: before each `orch_graph_finish blocked`, call
      `orch_progress_abort_open "<reason>"` (marks `error`, keeps a `blocked`
      already set by the loop); before `orch_graph_finish ok`,
      `orch_progress_set "pr-$num" done …`. Crashes and Ctrl-C are already
      covered by `orch_on_exit` once `ORCH_PROGRESS_IDS` is set
- [ ] `orch_cdamux_publish_worker`: the record's `cwd` is looked up as
      `<id>-issue-<id>`; also try the pr-fix worktree `<id>-fix`
- [ ] Check what the id changes elsewhere in a pr-fix run: graph nodes become
      `worker-pr-<N>`, the verifier prompt gets `ISSUE=pr-<N>`, `ci.sh` reports
      progress, the plain `verify ok` / `blocked` lines are replaced by progress
      lines, and the parent now gets a per-worker `done` or `error` message

## Test plan

Extend `skills/core/cda-dev/scripts/tests/test_pr_fix_graph_finish.sh` (stub
`gh`, stub agent, stub cdamux). The stub agent records the tmux session it runs
in.

- [ ] `ORCH_TMUX=1` on a throwaway tmux server (`TMUX_TMPDIR` temp dir, as in
      `test_tmux.sh`; skip without tmux): worker and reviewer ran in
      `orch-<run>-pr-77`
- [ ] The record of `pr-77` ends `done`; in the `changes_requested` case it ends
      `error`
- [ ] `ORCH_TMUX=0`: the agent ran outside tmux

`--sandbox` disabling tmux is already covered by `test_orch_tmux_default.sh`.

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] Live: during a real pr-fix run, `cdamux digest` lists `pr-<N>` and
      `cdamux worker peek pr-<N>` shows the pane
