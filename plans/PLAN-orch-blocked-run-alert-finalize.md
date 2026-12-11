# PLAN — orch: finalize blocked workers at run end

- **Status**: draft
- **PRD**: none (bug fix)
- **Card**: [[../foam/board/orch-blocked-run-alert|orch-blocked-run-alert]]
- **Date**: 2026-12-11

## Summary

At run end, `orch.sh` moves each of its `blocked` worker records to `error`. The
15-min alert only reads `blocked` records, so it stops without a cdamux change.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §3 | `blocked` = waiting on the orchestrator or a dependency; `error` = the worker failed. During the run `blocked` stays; only run end changes it |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §5 | One parent message per worker terminal state: finalizing must not send another |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | Without cdamux on PATH this is a silent no-op |

## Scope

### In scope

`skills/core/cda-dev/scripts/lib/` (`cdamux_state.sh`, `graph.sh`), one test, one
amendment line in ADR-011.

### Out of scope

- cdamux Rust code. Skipping ended runs inside `alert_long_blocked` would silence
  the alert but leave the record `blocked`, still needing `kill --force`.
- A run killed with SIGKILL: no exit handler runs, so the alert still fires once.
- A worker blocked for 15 min while other workers of the same run are still
  going: the run has not ended, so the alert still fires once.

## Tasks

- [ ] Add a helper in `cdamux_state.sh`: for each `$ORCH_REPO/.orch/run/<id>.status`
      starting with `blocked|`, run `cdamux state append agents <agent id>
      '{"status":"error"}'` (fail-open, `8>&-` like the other calls). Do not go
      through `orch_progress_set`: it replaces the record and handles messages
- [ ] Call it from `orch_graph_finish` (`graph.sh`), which every run end uses,
      including the interrupted path in `orch_on_exit`
- [ ] Check what a `blocked` → `error` change triggers (live board, events, state
      gc) and that none of it removes the worktree kept for inspection
- [ ] ADR-011: amendment line, "a blocked orch worker becomes `error` when its
      run ends"
- [ ] If `cda-orchestrator` tells the orchestrator to `kill --force` such a
      worker, update that line

## Test plan

In `skills/core/cda-dev/scripts/tests/test_parent_msg.sh` (stub cdamux):

- [ ] Set a worker `blocked`, then `orch_graph_finish blocked`: its record has
      status `error`, phase `blocked`, same message
- [ ] The parent inbox holds exactly one `kind=error` from that worker
- [ ] A `done` worker of the same run keeps status `done`

"No alert afterwards" follows from status `error`: `alert_long_blocked` selects
only `blocked`.

## Verification

- [ ] `bash scripts/verify.sh`
