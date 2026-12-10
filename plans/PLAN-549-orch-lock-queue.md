# PLAN-549 — queue jobs for the run that holds the repo lock

- **Status**: draft
- **PRD**: [[../prd/PRD-549-orch-lock-queue|PRD-549]]
- **GitHub**: [#549](https://github.com/chatondearu/ai-dev-kit/issues/549)
- **Date**: 2026-12-11

## Summary

When `.orch/orch.lock` is held, `orch-lock-retry.sh` writes its job to
`.orch/queue/` and exits 0 with `queued for run <id>`. The run holding the lock
drains the queue into its pool (at start, between slots, before release), sends
each job's terminal lines to the job's requester (decision 1a), and nothing is
lost when runs exit, die, or release mid-enqueue (decision 2a). The #462 wait +
one retry stays as the fallback when enqueue fails.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]] | Still one run per repo: only the lock holder drains |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] | Decision 4 amended 2026-12-11: enqueue first, wait + one retry as fallback; no worker spawn on 75; orch-auto and merge lock unchanged |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §5 | One terminal parent line per worker per run (marker); the parent is now per job |
| [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]] | `queued` / duplicate notices fit the inbox limit; `done` / `error` wake, `report` does not |
| [[../prd/PRD-356-orchestrator-actually-orchestrates|PRD-356]] / #360 | Never `cdamux worker spawn` as a lock fallback |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `skills/core/cda-dev/scripts/lib/queue.sh` (new): enqueue, validate, claim, requeue-stale, dedupe lookup
- `orch-lock-retry.sh`: enqueue on 75, post-enqueue lock check, fallback to the #462 path
- `orch.sh`: drain points in both modes; pr-fix body extracted to a function so it can run as a pool job; per-job parent; post-release queue check
- Tests next to `scripts/tests/test_lock_retry.sh`
- `cda-orchestrator` SKILL.md exit-75 text, `doc/orchestration.md` (the ADR-020 amendment lands with this plan)

### Out of scope

- orch-auto, `.orch/auto.lock`, `merge-lock.sh`
- Cross-repo queue, priorities, cancel
- cdamux Rust changes (the run JSON stays as is; queued ids show as normal progress rows)

## Technical approach

**Job file** — `.orch/queue/<UTC ts>-<rand>.json`, written to a temp name in the
same dir then `mv` (atomic on one filesystem):

```json
{"id":"…","created":"…","mode":"ready-pickup","issues":["540"],"pr":"",
 "requester":"a-xxxx","env":{"ORCH_SILENT_GRAPH_SECS":"900"}}
```

Env is an explicit allowlist in `lib/queue.sh` (`ORCH_SILENT_GRAPH_SECS`,
`ORCH_HEARTBEAT_SECS`, `ORCH_MAX_ITER`, `ORCH_AGENT`, …). Lock, run id and
repo variables are never copied. `orch_queue_validate` rejects an unknown mode,
a non-numeric PR, an issue id outside the foam/issue pattern, or an env key
outside the allowlist; a rejected file moves to `.orch/queue/bad/` and is
reported once.

**Claim** — `mv .orch/queue/<f> .orch/queue/claimed/<run_id>/<f>`. Rename is
atomic, so one job has one owner. At start, under the lock, every
`claimed/<other run_id>/` is moved back to the queue: the lock proves its run is
gone (flock dies with the process; the mkdir fallback already takes over a dead
pid). A finished job file is deleted after its worker's terminal line is sent.

**Drain points** (`orch_queue_drain`):

1. At start, after `orch_acquire_lock` and the stale-claim requeue.
2. In the ready-pickup pool loop, before each `orch_pool_slot` and after the
   own list is dispatched, until the queue is empty and the pool is drained.
3. In pr-fix mode, after its own PR: drain into the pool the same way.
4. Exit (flock: close fd 8; mkdir: `_orch_release_lock`), then: queue
   non-empty → start a detached drain run (`orch.sh --mode drain --repo R`). A
   75 there means another run holds the lock and will drain.

Launcher side, after enqueue: `lock_is_free` → start the same drain run. With
"write job, then check lock" in the launcher and "release lock, then check
queue" in the run, at least one side sees both the job and the free lock.

**Pool jobs** — ready-pickup issues from a job join `ISSUES` (summary and
cleanup loops then cover them) and run in the existing subshell with
`CDAMUX_AGENT_ID=<requester>` and the job env exported. pr-fix: move the inline
`pr-fix)` body (`orch.sh` ~L828–967) into `orch_pr_fix_one <pr>` so the case
branch and a pool job call the same code. Frontier check: queued numeric issues
go through `orch_frontier_partition`; held ones are reported to the requester.

**Dedupe** — before claiming, collect owned ids: `ISSUES` of this run, PRs in
flight, every queue and claimed file. A job whose issue/PR is owned drops that
id and sends the requester one `kind=done` line: `#N already in run <id>`. An
empty job is deleted.

**Parent routing (1a)** — `orch_cdamux_parent_msg_worker` already reads
`CDAMUX_AGENT_ID`; the pool subshell sets it per job, so no signature change.
The run-end line stays with the holder's parent; each requester also gets one
`kind=report` `job <id> finished in run <run_id>` when its job's last id ends.

## Tasks

- [ ] `lib/queue.sh`: `orch_queue_enqueue`, `orch_queue_validate`, `orch_queue_claim`, `orch_queue_requeue_stale`, `orch_queue_owned_ids`
- [ ] `orch-lock-retry.sh`: on 75 enqueue + print `queued for run <id>` + exit 0; post-enqueue lock check starts a drain run; enqueue failure → current wait + one retry
- [ ] `orch.sh`: `--mode drain` (no own job: requeue stale, drain, exit); drain at start and in the pool loop
- [ ] `orch.sh`: extract `orch_pr_fix_one`; pr-fix mode drains after its PR
- [ ] Per-job `CDAMUX_AGENT_ID` + env in the pool subshell; requester job-end line
- [ ] Dedupe + frontier check for queued ids
- [ ] Post-release queue check (fd 8 closed first under flock)
- [ ] Update `cda-orchestrator` SKILL.md exit-75 paragraph and `doc/orchestration.md` to match the ADR-020 amendment 2026-12-11

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A job enqueued after the last drain and before release is stranded | Two-sided check: run re-checks the queue after release; launcher re-checks the lock after enqueue |
| A killed run strands its claimed jobs | Next lock holder requeues every `claimed/<other run>/` |
| Two workers on one issue (queue + active run) | Dedupe against `ISSUES`, the queue and claimed dirs before claiming |
| Queued issues clobber `.orch/run` of the active run | Queued ids join the running pool; no second `.orch/run` reset |
| fd 8 inherited by children keeps the flock after "release" | Post-release check runs after closing fd 8; the drain run's own 75 means someone else drains — exit quietly |
| A crafted job file injects env or args | Validate mode/ids/env allowlist; never `eval`; bad files go to `queue/bad/` |
| `orch.sh` grows further | Queue logic in `lib/queue.sh`; `orch.sh` only calls it |

## Test plan

Seam: the launcher's enqueue decision and the run's drain loop, with a fixture
lock holder and a fake orch binary (as `test_lock_retry.sh`).

- [ ] Lock held → one job file, `queued for run <id>` on stdout, exit 0, fake orch called once
- [ ] Holder drains a ready-pickup job between slots; the requester inbox gets the worker's `done`, the holder's parent does not
- [ ] pr-fix job runs through `orch_pr_fix_one` in the pool
- [ ] Same issue twice / already in run → one worker, one duplicate line
- [ ] Run exits with jobs left → files remain; next `orch.sh` drains them first
- [ ] Lock released between enqueue and launcher exit, both orderings → the job runs once
- [ ] Killed run's claimed job → requeued at next start, runs once
- [ ] Invalid job file → `queue/bad/`, not run
- [ ] Unwritable queue dir → #462 wait + one retry path
- [ ] mkdir-lock fallback (no `flock` on PATH) passes the same enqueue / drain cases

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] Skill text, `doc/orchestration.md` and ADR-020 amendment agree
