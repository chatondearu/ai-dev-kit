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
- `orch-lock-retry.sh`: enqueue on 75, detached drain waiter (`--drain`), fallback to the #462 path
- `orch.sh`: drain points in both modes; per-PR part of pr-fix extracted to a function so it can run as a pool job; post-release queue check
- `lib/cdamux_state.sh`: per-job recipient (`ORCH_JOB_REQUESTER`)
- Tests in `skills/core/cda-dev/scripts/tests/`, next to `test_lock_retry.sh`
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
`claimed/<other run_id>/` is moved back to the queue. Children inherit the lock
fd (`exec 8>` in `lib/lock.sh`), so a free flock means the run **and** every
child holding fd 8 are gone; pool workers must keep it. If #550 closes fd 8 in
pool workers, the requeue must also skip claims whose worker pid is alive. The
mkdir fallback already takes over a dead pid.

**Job file removal** — the job subshell does it. Each per-id subshell writes a
`<file>.<id>.done` marker after its terminal line; the one that finds every id
marked renames the job file (only one rename wins), sends the job-end line and
deletes file and markers. A requeued job skips marked ids.

**Drain points** (`orch_queue_drain`):

1. At start, after `orch_acquire_lock` and the stale-claim requeue.
2. In the pool loop, while a worker runs or the queue is non-empty: free slot
   and queued job → dispatch; else poll and reap. No blocking `wait -n` here, so
   a job enqueued mid-run starts as soon as a slot is free.
3. pr-fix mode dispatches its own PR into the same pool, so the queue drains
   while that PR waits on CI (`ORCH_CI_TIMEOUT`, 30 min).
4. The `MAX_P<=1` branch never calls `orch_pool_slot`: it calls
   `orch_queue_drain` after each own issue and until the queue is empty, one job
   at a time, each in a subshell.
5. Exit (flock: close fd 8; mkdir: `_orch_release_lock`), then: queue
   non-empty → start the detached drain waiter.

**Drain waiter** (`orch-lock-retry.sh --drain <job>`, detached) — the launcher
starts one after every enqueue, whatever the lock state; the run starts one at
step 5. It loops while the job file exists (queued or claimed): lock free → run
`orch.sh --mode drain --repo R`; lock held, or that run exits 75 → sleep and
retry. It never exits quietly on 75: a killed run (`orch_on_signal` covers
INT/TERM only) can leave children holding fd 8, so "held" does not prove a run
will drain. The wait is bounded by `ORCH_QUEUE_WAIT_SECS` (default 14400); on
expiry the requester gets one `kind=error` naming the job and the holding run,
and the job file stays for the next run. A holder that never exits (heartbeat
loop after SIGKILL) is fixed by #550.

**Pool jobs** — ready-pickup issues from a job join `ISSUES` (summary and
cleanup loops then cover them) and run in the existing subshell with
`ORCH_JOB_REQUESTER=<requester>` and the job env exported.

**pr-fix split** — the `pr-fix)` body (`orch.sh` ~L828–967) mixes run-level and
per-PR steps. Moving it whole would make a queued PR wipe the holder's graph
(`orch_graph_init` publishes `nodes:[]` for the same run id) and finish the
holder's run (`orch_graph_finish` sets the run status and writes the
`.parent_msg_run` marker, which suppresses the real run-end line).

| Stays in the `pr-fix)` branch (run-level) | Moves into `orch_pr_fix_one <pr>` (per-PR) |
| ----------------------------------------- | ------------------------------------------ |
| `orch_acquire_lock`, `ORCH_RUN_LIVE`, `orch_sync_default` | PR metadata guards, review feedback |
| `orch_board_reconcile` (before and after) | Worktree, prompt |
| `orch_graph_init`, `orch_graph_finish` | `ORCH_VERIFY_TRUST=untrusted`, `ORCH_WT`, `ORCH_PUSH_BRANCH` |
| `orch_heartbeat_start` | Worker loop, review gate, CI checks, mergeable |
| `orch_free_build_dirs` | `--force-clean` worktree removal |

`orch_pr_fix_one` returns instead of exiting, calls nothing from the left column
and always runs in a subshell, so its exports never reach sibling workers. It
ends with `orch_progress_set pr-<n> done|blocked <reason>`: pr-fix sends only a
run-end line today, and this is the requester's terminal line.

**Frontier check** — queued numeric issues go through
`orch_frontier_partition`. A held id is dropped from the job and the drain sends
the requester one `kind=error` `#N held: blocked by open #M` with
`orch_cdamux_msg_send`. The progress path cannot carry it:
`orch_cdamux_parent_msg_worker` drops `waiting on #…` messages.

**Dedupe** — before claiming, collect owned ids: `ISSUES` of this run, PRs in
flight, every queue and claimed file. A job whose issue/PR is owned drops that
id and sends the requester one `kind=done` line: `#N already in run <id>`. An
empty job is deleted.

**Parent routing (1a)** — the job subshell keeps `CDAMUX_AGENT_ID`. Overriding
it would re-parent the holder's run: every graph write stamps it as the run
JSON `parent` (`orch_graph_upsert_node` → `orch_graph_locked_jq` →
`orch_cdamux_publish_run_json`). Instead only `orch_cdamux_parent_msg_worker`
and `orch_cdamux_publish_worker` read
`${ORCH_JOB_REQUESTER-${CDAMUX_AGENT_ID:-}}` (set but empty → no recipient,
never the holder's parent). The main process keeps a queued id → requester map
so `orch_progress_abort_open` routes an interrupted job the same way. The
run-end line stays with the holder's parent; each requester also gets one
`kind=report` `job <id> finished in run <run_id>` when its job's last id ends.

## Tasks

- [ ] `lib/queue.sh`: `orch_queue_enqueue`, `orch_queue_validate`, `orch_queue_claim`, `orch_queue_requeue_stale`, `orch_queue_owned_ids`
- [ ] `orch-lock-retry.sh`: on 75 enqueue + start the drain waiter + print `queued for run <id>` + exit 0; enqueue failure → current wait + one retry
- [ ] `orch-lock-retry.sh --drain`: bounded wait, retry on 75, `kind=error` on expiry
- [ ] `orch.sh`: `--mode drain` (no own job: requeue stale, drain, exit); drain at start, in the pool loop and in the `MAX_P<=1` branch
- [ ] `orch.sh`: split pr-fix (run-level / `orch_pr_fix_one`); own PR runs in the pool
- [ ] `ORCH_JOB_REQUESTER` + job env in the job subshell; requester job-end line; job file removal
- [ ] Dedupe + frontier check (explicit held line) for queued ids
- [ ] Post-release queue check (fd 8 closed first under flock)
- [ ] Update `cda-orchestrator` SKILL.md exit-75 paragraph and `doc/orchestration.md` to match the ADR-020 amendment 2026-12-11

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A job enqueued after the last drain and before release is stranded | Two-sided check: run re-checks the queue after release; the launcher's drain waiter re-checks the lock after enqueue |
| A killed run strands its claimed jobs | The drain waiter outlives it; the next lock holder requeues every `claimed/<other run>/` |
| A queued job rewrites the holder's run (parent, graph, status, run-end) | `ORCH_JOB_REQUESTER` instead of `CDAMUX_AGENT_ID`; `orch_pr_fix_one` has no run-level calls |
| Two workers on one issue (queue + active run) | Dedupe against `ISSUES`, the queue and claimed dirs before claiming |
| Queued issues clobber `.orch/run` of the active run | Queued ids join the running pool; no second `.orch/run` reset |
| fd 8 inherited by children keeps the flock after the run dies or "releases" | The drain waiter retries on 75 within a bound, then reports `kind=error`; leaked helper fds are #550 |
| A crafted job file injects env or args | Validate mode/ids/env allowlist; never `eval`; bad files go to `queue/bad/` |
| `orch.sh` grows further | Queue logic in `lib/queue.sh`; `orch.sh` only calls it |

## Test plan

Seam: the launcher's enqueue decision and the run's drain loop, with a fixture
lock holder and a fake orch binary (as `test_lock_retry.sh`).

- [ ] Lock held → one job file, `queued for run <id>` on stdout, exit 0, fake orch called once
- [ ] Holder drains a ready-pickup job between slots; the requester inbox gets the worker's `done`, the holder's parent does not; the holder's run JSON `parent` is unchanged
- [ ] pr-fix job runs through `orch_pr_fix_one` in the pool: holder graph nodes and `running` status survive, the holder's run-end line is still sent
- [ ] pr-fix holder starts a queued job while its own PR is still running
- [ ] `--max-parallel 1` drains the queue
- [ ] Held queued issue → requester gets one `error` naming the blocker
- [ ] Two-issue job → file deleted once, after the second terminal line
- [ ] Same issue twice / already in run → one worker, one duplicate line
- [ ] Run exits with jobs left → files remain; next `orch.sh` drains them first
- [ ] Lock released between enqueue and launcher exit, both orderings → the job runs once
- [ ] Killed run's claimed job → requeued at next start, runs once
- [ ] Lingering fd-8 holder (run gone, a child still holds the lock) → the waiter keeps retrying; child exits → job runs once
- [ ] Same holder past `ORCH_QUEUE_WAIT_SECS` → one `error` to the requester, job still queued
- [ ] Invalid job file → `queue/bad/`, not run
- [ ] Unwritable queue dir → #462 wait + one retry path
- [ ] mkdir-lock fallback (no `flock` on PATH) passes the same enqueue / drain cases

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] Skill text, `doc/orchestration.md` and ADR-020 amendment agree
