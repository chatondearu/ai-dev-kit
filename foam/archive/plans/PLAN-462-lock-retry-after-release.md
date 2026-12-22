# PLAN-462 — fix(orch): retry exit 75 only after the repo lock is released

- **Status**: in-review
- **PRD**: [[../../prd/PRD-459-orch-run-liveness|PRD-459]]
- **GitHub**: [#462](https://github.com/chatondearu/ai-dev-kit/issues/462)
- **Date**: 2026-12-03

## Summary

A second `orch.sh` that finds `.orch/orch.lock` held exits 75. Retrying in the
same second starts nothing useful and hides the holding run id. The launcher
reports `lock held by run <id>`, waits until that flock is released, then runs
the same command once.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-020-orch-run-liveness|ADR-020]] | Wait for release, one retry, report the holding run id |
| [[../../decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]] | Still one run at a time; do not take the lock from a live holder |
| [[../../prd/PRD-356-orchestrator-actually-orchestrates|PRD-356]] / #360 | Do not spawn workers as the exit-75 fallback |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Background launcher: on exit 75, parent `kind=report` with the run id orch already prints, wait until the flock is free, exec the same `orch.sh` once
- A second 75 reports and stops (no third run)
- Orchestrator contract text matches the launcher (no immediate in-turn retry, no foreground sleep)
- Test with a held flock that is released later

### Out of scope

- orch-auto's timer (its next tick is already the retry)
- `merge-lock.sh` and `.orch/merge.lock`
- Deleting a live pid's lock directory
- Spawning `cdamux worker` for the issues while the lock is held

## Technical approach

The wait lives in a launcher the orchestrator starts in the background, the
same way it already starts `orch.sh`. The waiter watches the flock (poll or
inotify). It does not hold the lock during the wait. After release, one
`orch.sh` invocation acquires it normally. The orchestrator skill tells the
session to use this launcher and not to start a second `orch.sh` itself when
the first exit is 75. Update that skill and the exit-75 paragraph in
`doc/orchestration.md` together.

## Tasks

- [x] Exit 75 parses the existing `lock held by run <id>` line and sends that text to the parent before waiting
- [x] The second `orch.sh` does not start until the flock can be taken by a new process
- [x] If that retry exits 75, the launcher stops and reports; it does not loop
- [x] The orchestrator contract no longer says to retry immediately or to spawn workers on 75
- [x] Operator doc states: exit 75 waits for release, then one retry

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The waiter and the holder deadlock | The waiter must not flock the file while the holder still has it |
| A foreground wait breaks the orchestrator's end-the-turn rule | The launcher is the background process; the orchestrator turn does not sleep |
| A dead holder leaves a flock | flock drops when the holder exits; do not add a second stale-pid takeover |

## Test plan

Seam: the launcher's decision to start the second run.

- [x] Hold the flock in a fixture process; the launcher reports the run id and does not start `orch.sh`
- [x] Release the flock; exactly one `orch.sh` starts
- [x] That run exits 75 again; no further start

## Verification

- [x] `bash scripts/verify.sh`
- [x] Skill text and the orch operator doc agree with ADR-020 decision 4
