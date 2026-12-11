# PRD-549 — queue jobs for the run that holds the repo lock

- **Status**: approved
- **GitHub**: [#549](https://github.com/chatondearu/ai-dev-kit/issues/549)
- **Date**: 2026-12-11
- **Tags**: #product #orchestration #cdamux

## Problem

One `orch.sh` run per repo holds `.orch/orch.lock` ([[../foam/decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]]).
A second dispatch exits 75; since #462 the launcher waits for release, then
retries once ([[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] decision 4).
On 2026-12-10/11, three pr-fix runs (#540, #541, #542) waited hours behind
another session's ready-pickup run on the same lock. One launcher hit a second
75 and gave up, so its job was lost. The active run had free pool slots the
whole time.

## Goals

- [ ] A dispatch that finds the lock held hands its job to the run holding it and returns at once
- [ ] The holding run runs that job in its own pool, within `ORCH_MAX_PARALLEL`
- [ ] The requester, not the holder's parent, hears the job's outcome
- [ ] No queued job is lost: not when the run exits, not when the lock is freed mid-enqueue, not when a run dies

## Non-goals

- Spawning `cdamux worker` while the lock is held (closed #360, [[PRD-356-orchestrator-actually-orchestrates|PRD-356]])
- orch-auto's timer and `.orch/auto.lock`; `merge-lock.sh` and `.orch/merge.lock`
- Cross-repo queues, job priority, cancelling a queued job
- Taking the lock from a live holder

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Orchestrator dispatching a pr-fix while another session's ready-pickup runs | Gets `queued for run <id>` at once; later its own `done` / `error` line for the PR |
| Orchestrator re-dispatching an issue already in the run | Gets one line naming the owning run; no second worker |
| Next dispatch after a run exited with jobs left | Its `orch.sh` runs the leftover jobs first |
| Run killed mid-job | The next run re-queues the claimed job and runs it once |

## Requirements

### Functional

- [ ] On exit 75 the launcher writes one job file to `.orch/queue/` (atomic: temp + `mv`) with mode, issues or PR, requester `CDAMUX_AGENT_ID`, and an `ORCH_*` env allowlist; prints `queued for run <id>`; exits 0
- [ ] `orch.sh` drains at start, between pool slots, and before releasing the lock
- [ ] A job is claimed by atomic rename into a per-run dir; claims of a run that no longer holds the lock return to the queue at the next start, once their workers have exited
- [ ] Dedupe across the active run, the queue and claimed dirs: one worker per issue / PR (ADR-020 alternatives: two workers on one issue race)
- [ ] Queued numeric issues pass the `Blocked by:` frontier check
- [ ] Owner decision **1a**: a job's `done` / `blocked` / `error` go to the job's requester
- [ ] Owner decision **2a**: the queue is durable; the run re-checks it after releasing the lock, the launcher re-checks the lock after enqueue; whichever sees work + free lock starts a drain run
- [ ] A lock still held by children of a dead run is retried for a bounded time; on expiry the requester gets an `error` and the job stays queued
- [ ] Enqueue impossible → today's exit-75 wait + one retry (#462)

### Non-functional

- [ ] Job files are validated before use (mode enum, numeric PR, issue id pattern, env allowlist); never `eval`ed
- [ ] Parent lines stay within the inbox limit ([[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]])
- [ ] Bash + `jq` only, same as `orch.sh`; works with the mkdir lock fallback (no `flock`)
- [ ] Tests use a fixture lock holder and a fake orch binary, as `test_lock_retry.sh`
- [ ] Verify: `bash scripts/verify.sh`

## Related project memory

- ADRs: [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] (decision 4, amended 2026-12-11), [[../foam/decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]], [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §5, [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]], [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]]
- Prior: [[PRD-459-orch-run-liveness|PRD-459]] / #462 (exit 75 waits, one retry)

## Open questions

None. Decisions 1a and 2a: owner GO 2026-12-11.

## Success metrics

- A dispatch behind a held lock starts work within one pool slot of the holder, not after the holder exits
- Zero lost jobs in the test matrix (run exit, lock freed mid-enqueue, killed run)

## Implementation pointer

`plans/PLAN-549-orch-lock-queue.md`
