# PLAN-549 — queue jobs for the run that holds the repo lock

- **Status**: in review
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
| [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]] | `queued` / duplicate notices fit the inbox limit; `done` / `error` wake, `report` does not. The duplicate notice is `report`: it is not an outcome and asks for no action |
| [[../prd/PRD-356-orchestrator-actually-orchestrates|PRD-356]] / #360 | Never `cdamux worker spawn` as a lock fallback |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `skills/core/cda-dev/scripts/lib/queue.sh` (new): enqueue, validate, claim, requeue-stale, dedupe lookup
- `orch-lock-retry.sh`: enqueue on 75, detached drain waiter (`--drain`), fallback to the #462 path
- `orch.sh`: drain points in every holder mode (ready-pickup, pr-fix, drain); per-PR part of pr-fix extracted to a function so it can run as a pool job; post-release queue check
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
atomic, so one job has one owner. Each job subshell writes its `$BASHPID` to
`claimed/<run_id>/<f>.<id>.pid` as its first action, before any worker starts.
At start, under the lock, every claim in `claimed/<other run_id>/` is moved back
to the queue, **unless one of its pid files names a live process**: that claim
stays where it is. A free lock does not prove the other run's workers are gone.
Since #550, `_orch_release_lock` runs `flock -u 8`, which frees the lock even
while pool subshells hold a copy of fd 8, and `orch_on_exit` does not kill the
pool. The mkdir fallback also takes over as soon as the main pid is dead. So the
pid check is unconditional, in both lock modes.

**Job file removal** — the job subshell does it. Each per-id subshell writes a
`<file>.<id>.done` marker after its terminal line; the one that finds every id
marked renames the job file (only one rename wins), sends the job-end line and
deletes file, markers and pid files. A requeued job skips marked ids.

**Drain points** (`orch_queue_drain`):

1. At start, after `orch_acquire_lock`, the run-level setup (see **Holder
   modes**) and the stale-claim requeue.
2. In the pool loop, while a worker runs or the queue is non-empty: free slot
   and queued job → dispatch; else poll and reap. No blocking `wait -n` here, so
   a job enqueued mid-run starts as soon as a slot is free.
3. pr-fix mode dispatches its own PR into the same pool, so the queue drains
   while that PR waits on CI (`ORCH_CI_TIMEOUT`, 30 min).
4. The `MAX_P<=1` branch never calls `orch_pool_slot`: it calls
   `orch_queue_drain` after each own issue and until the queue is empty, one job
   at a time, each in a subshell.
5. Exit: `_orch_release_lock` (both lock modes), then: queue non-empty → start
   the detached drain waiter.

**Drain waiter** (`orch-lock-retry.sh --drain <job>`, detached) — the launcher
starts one after every enqueue, whatever the lock state; the run starts one at
step 5. It loops while the job file exists (queued or claimed): claim with a
live worker pid → sleep and retry; else lock free → run
`orch.sh --mode drain --repo R`; lock held, or that run exits 75 → sleep and
retry. It never exits quietly on 75: a SIGKILLed run skips its exit trap, and its
pool subshells keep the lock through their copy of fd 8 until they exit, so
"held" does not prove a run will drain. (A run that exits through its trap
unlocks at once, and the heartbeat and dashboard loops do not hold fd 8, #550.)
The bound `ORCH_QUEUE_WAIT_SECS` (default 14400) counts only time with no live
holder and no live worker on the job: each holder writes its pid to
`.orch/queue/holder.pid` right after taking the lock, and the waiter restarts the
clock whenever that pid, or a pid of the job's claim, is alive. So a job waiting
for a slot in a live holder, or running, never expires, however long it takes. On
expiry the requester gets one `kind=error` naming the job and the holding run,
and the job file stays for the next run.

**Pool jobs** — queued ids never join `ISSUES`, which stays the holder's own
list. `any_blocked`, `--fail-fast`, the integrator and the end-of-run summary
therefore see only the holder's work. Both `.orch/run/*.rc` globs (`orch.sh`
fail-fast loop and end-of-run scan) become loops over `ISSUES`, because queued
jobs write their `.rc` into the same dir. The main process adds queued ids only
to `ORCH_PROGRESS_IDS` and the requester map, for the interrupt path.

**Job finalizer** — a queued ready-pickup issue is finished inside its own pool
subshell, so ready-pickup, pr-fix and drain holders all do the same thing. The
subshell exports `ORCH_JOB_REQUESTER=<requester>` and the job env, then runs:

1. `orch_job_reset <id>`: remove `.orch/run/<id>.{rc,status,json}` and
   `.orch/run/<run_id>.<id>.parent_msg`, so an earlier attempt in the same run
   cannot supply the result or suppress the terminal line.
2. `orch_ready_pickup_one <id>`.
3. `orch_job_finalize <file> <id>`:
   - no `.rc` → `orch_progress_set <id> error "no worker status file"`;
   - print the `summary #<id> …` line to the holder's log;
   - rc 0 → remove the issue's worktree (`orch-cleanup.sh --apply <name>`; not
     `orch_cleanup_done`, whose `orch_free_build_dirs` is run-level);
   - write the `.done` marker; the last id of the job sends the requester's
     `job <id> finished` line (see **Job file removal**).

A queued pr-fix job runs `orch_pr_fix_one <pr>`, then the same finalizer for
`pr-<n>` (summary and marker; its worktree follows `--force-clean`).

**Holder modes** — one helper, `orch_run_setup`, runs under the lock before the
first drain: `orch_sync_default`, `orch_board_reconcile`, the `.orch/run` reset
(today only in ready-pickup, `orch.sh` ~L721), `orch_graph_init`,
`orch_heartbeat_start`. Nothing resets all of `.orch/run` after the first
dispatch.

| Holder | Own work | Run outcome and exit code | After the pool is empty |
| ------ | -------- | ------------------------- | ----------------------- |
| ready-pickup | `ISSUES` | Own `ISSUES` only | Integrator, summary and cleanup of own `ISSUES`; board reconcile; free build dirs; `orch_graph_finish` |
| pr-fix | One PR, which writes `.orch/run/pr-<n>.rc` | That file only | Board reconcile; free build dirs; `orch_graph_finish` |
| drain | None | Always `ok`, exit 0: each job's outcome belongs to its requester | Board reconcile; free build dirs; `orch_graph_finish ok` |

`--mode drain` unsets `CDAMUX_AGENT_ID` before the setup. It has no parent of its
own, so it sends no heartbeat and no run-end line, and its run JSON has
`parent: null`. Job lines still reach each requester through
`ORCH_JOB_REQUESTER`. It runs no integrator.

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

The run-level calls that happen before the first dispatch move into
`orch_run_setup` (**Holder modes**).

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
id and sends the requester one `kind=report` line: `#N not queued: already in
run <id>`. It is not `done`, because the issue is not finished; the outcome goes
to whoever dispatched it first. An empty job is deleted.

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

- [x] `lib/queue.sh`: `orch_queue_enqueue`, `orch_queue_validate`, `orch_queue_claim`, `orch_queue_requeue_stale` (skips claims with a live worker pid), `orch_queue_owned_ids`
- [x] Job subshell records its `$BASHPID` in the claim before any worker starts
- [x] `orch-lock-retry.sh`: on 75 enqueue + start the drain waiter + print `queued for run <id>` + exit 0; enqueue failure → current wait + one retry
- [x] `orch-lock-retry.sh --drain`: retry on 75, bound counted only without a live holder (`holder.pid`), `kind=error` on expiry
- [x] `orch.sh`: `orch_run_setup` shared by the three holder modes; write `holder.pid`
- [x] `orch.sh`: `--mode drain` (no own job, no parent: setup, requeue stale, drain, finish `ok`); drain at start, in the pool loop and in the `MAX_P<=1` branch
- [x] `orch.sh`: both `*.rc` globs become loops over the holder's `ISSUES`
- [x] `lib/queue.sh`: `orch_job_reset`, `orch_job_finalize`
- [x] `orch.sh`: split pr-fix (run-level / `orch_pr_fix_one`); own PR runs in the pool
- [x] `ORCH_JOB_REQUESTER` + job env in the job subshell; requester job-end line; job file removal
- [x] Dedupe + frontier check (explicit held line) for queued ids
- [x] Post-release queue check (after `_orch_release_lock`)
- [x] Update `cda-orchestrator` SKILL.md exit-75 paragraph and `doc/orchestration.md` to match the ADR-020 amendment 2026-12-11

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A job enqueued after the last drain and before release is stranded | Two-sided check: run re-checks the queue after release; the launcher's drain waiter re-checks the lock after enqueue |
| A killed run strands its claimed jobs | The drain waiter outlives it; the next lock holder requeues each claim in `claimed/<other run>/` whose workers have exited |
| A crashed run frees the lock while its pool workers still run → second worker on the same issue | The requeue skips a claim while its worker pid is alive; the claim still counts for dedupe |
| A queued job rewrites the holder's run (parent, graph, status, run-end) | `ORCH_JOB_REQUESTER` instead of `CDAMUX_AGENT_ID`; `orch_pr_fix_one` has no run-level calls; queued ids stay out of `ISSUES` and are finished in their own subshell |
| Two workers on one issue (queue + active run) | Dedupe against `ISSUES`, the queue and claimed dirs before claiming |
| Queued issues clobber `.orch/run` of the active run | Queued ids join the running pool; no second `.orch/run` reset |
| A SIGKILLed run's pool subshells keep the flock through fd 8 (a normal release unlocks at once, #550) | The drain waiter retries on 75; with no live holder or job worker for the whole bound it reports `kind=error` |
| A crafted job file injects env or args | Validate mode/ids/env allowlist; never `eval`; bad files go to `queue/bad/` |
| `orch.sh` grows further | Queue logic in `lib/queue.sh`; `orch.sh` only calls it |

## Test plan

Seam: the launcher's enqueue decision and the run's drain loop, with a fixture
lock holder and a fake orch binary (as `test_lock_retry.sh`).

- [x] Lock held → one job file, `queued for run <id>` on stdout, exit 0, fake orch called once
- [x] Holder drains a ready-pickup job between slots; the requester inbox gets the worker's `done`, the holder's parent does not; the holder's run JSON `parent` is unchanged
- [x] pr-fix job runs through `orch_pr_fix_one` in the pool: holder graph nodes and `running` status survive, the holder's run-end line is still sent
- [x] pr-fix holder starts a queued job while its own PR is still running
- [x] `--max-parallel 1` drains the queue
- [x] Queued job fails under the holder's `--fail-fast` → all own issues still run, holder exit 0 and run status `ok`; the requester gets the `error`
- [x] pr-fix holder and `--mode drain` each finish a ready-pickup job: terminal line, worktree removed on success, job-end line, job file deleted
- [x] Queued worker that writes no `.rc` → requester gets `error` "no worker status file"
- [x] `--mode drain` with `CDAMUX_AGENT_ID` set → no heartbeat or run-end line; run JSON `parent` is null
- [x] Held queued issue → requester gets one `error` naming the blocker
- [x] Two-issue job → file deleted once, after the second terminal line
- [x] Same issue twice / already in run → one worker, one `report` duplicate line
- [x] Run exits with jobs left → files remain; next `orch.sh` drains them first
- [x] Lock released between enqueue and launcher exit, both orderings → the job runs once
- [x] Killed run's claimed job → requeued at next start, runs once
- [x] Crash exit with a live pool worker → claim not requeued, one worker (flock and mkdir lock)
- [x] Lingering fd-8 holder (run gone, a child still holds the lock) → the waiter keeps retrying; child exits → job runs once
- [x] Same holder past `ORCH_QUEUE_WAIT_SECS` → one `error` to the requester, job still queued
- [x] Live holder past `ORCH_QUEUE_WAIT_SECS` (job queued, then claimed) → no `error`
- [x] Invalid job file → `queue/bad/`, not run
- [x] Unwritable queue dir → #462 wait + one retry path
- [x] mkdir-lock fallback (no `flock` on PATH) passes the same enqueue / drain cases

## Implementation notes

- Dedupe runs right after the claim (only the lock holder claims, so the order is
  the same); dropped ids get a `.done` marker so the job still ends.
- A `--graph-plan` holder does not drain; the post-release check gives any queued
  job a waiter. `--sandbox` and `--graph-plan` jobs are not queueable: they take
  the #462 fallback.
- Tests: `tests/test_lock_queue.sh` (queue, waiter, holders);
  `tests/test_lock_retry.sh` keeps the fallback.

## Verification

- [x] `bash scripts/verify.sh`
- [x] Skill text, `doc/orchestration.md` and ADR-020 amendment agree
