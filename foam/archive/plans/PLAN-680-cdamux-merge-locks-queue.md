# PLAN-680 — `cdamux merge`, run lock and job queue

- **Status**: shipped
- **PRD**: [[../prd/PRD-680-cdamux-merge-locks-queue|PRD-680]]
- **GitHub**: [#680](https://github.com/chatondearu/ai-dev-kit/issues/680) — slices #729–#732
- **Date**: 2026-12-19

## Summary

One lock module (run, merge), the job queue with a drain command, and `cdamux merge` with the ADR-016 gate and the semantics of `merge-lock.sh`. Design: audit §7 rows 19–21, roadmap slice 8. #717 / PR #718 (merge-lock auto-rebase) is merged in bash: counted as done, its behaviour is ported inside slice 3 with its tests, not re-planned.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]] | Proposed with this plan; accepted in slice #732; supersedes ADR-020 decision 4 and its 2026-12-11 queue amendment in part, amends the ADR-002 run lock (same semantics) |
| [[../../decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]] | "One run at a time (`flock`)" kept; it has no queue (the queue is the ADR-020 amendment) |
| [[../../decisions/ADR-016-foam-first-kanban|ADR-016]] | Accepted in slice #732 with `cdamux merge` as the merger; allowlist and "workers never merge" unchanged |
| [[../../decisions/ADR-031-cdamux-run|ADR-031]] | `cdamux run` exists (slice #724) before it can exit 75 on a held lock (wired in slice #730, not in the lock module) |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | `lock`, `queue`, `pr` events through the single append path; `locks` projection on the fold of #719 |
| [[../../decisions/ADR-020-orch-run-liveness|ADR-020]] | Decision 4 (queue on exit 75, amended 2026-12-11) and the exit-75 notices ported here; the rest is split by ADR-031 |
| [[../../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] | The review gate stays in bash (`lib/meta.sh:69` checks the verdict before calling the merge) until epic #681; `cdamux merge` refuses on allowlist, CI and lock only (ADR-032 decision 7) |
| [[../../decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrapping in code or tests |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Lock module and `cdamux run` exit 75; queue, drain and `locks` projection; `cdamux merge` with gate, rebase-when-behind port, board reconcile call; contention acceptance and docs.
- Test-first translation of the bash suites listed per slice.

### Out of scope

- Review verdict gate (#668), PR watch, pr-fix, `--watch`, shims, skill rewrites, script deletion (epics #681, #682).
- Editing `merge-lock.sh`, `orch-lock-retry.sh` or `lib/{lock,queue,meta}.sh`.

## Technical approach

`lock.rs` in `cdamux-core`: flock on the same files as bash (`.orch/orch.lock` + `.run`, `.orch/merge.lock`), mkdir + pid fallback, takeover of a dead pid, fds not inherited; every transition appends a `lock` event. `queue.rs`: the `.orch/queue/` layout as cache, `queue` events as truth, jobs validated as data; `cdamux run drain` claims by rename. `merge.rs`: allowlist predicate over PR files and worktree diff, `gh pr merge --rebase --match-head-commit`, the rebase path of #718 in a temporary worktree, `pr` events with idempotency key `pr.merge:<repo>#<n>:<sha>`, one board reconcile after the lock is released. `cdamux-cli`: `cdamux merge`, `cdamux run --queue|drain`. Contract kept: file names, exit codes, `orch: allow-no-checks`, env names.

## Slices

One PR each. "Blocked by" lists only hard dependencies. #724 (`cdamux run`), #719 (proj fold) and #728 (run docs) come from [[PLAN-679-cdamux-run-core|PLAN-679]] and [[PLAN-673-event-log-v2|PLAN-673]].

| Slice | Issue | Blocked by | Row | Tasks |
| ----- | ----- | ---------- | --- | ----- |
| 1 | #729 | #673 | 19 | Lock module (run, merge) with `lock` events, shared files with bash; tested without `cdamux run` (bash holder vs Rust holder). The exit-75 wiring of `cdamux run` moves to slice 2 |
| 2 | #730 | #729, #719, #724 | 20 | `cdamux run` exits 75 with the holder's run id and the ADR-020 notices; queue + drain; `cdamux run --queue`, `run drain`; `locks` projection; requester lines |
| 3 | #731 | #729 | 21 | `cdamux merge`: gate, allowlist, merge lock, refuse-when-behind, #718 rebase port, reconcile, exit 0/1/2/75 |
| 4 | #732 | #730, #731, #728 | — | Contention acceptance; ADR-032 and ADR-016 accepted; ADR-020 queue superseded in part, ADR-002 noted amended; docs |

Order when unblocked: 1, then 2 ∥ 3, then 4. Slice 1 waits only for the log (#673); slice 3 starts as soon as #729 merges, without waiting for `cdamux run`. Slice 2 is the one that waits for #724 (deep in epic #679).

## Tasks

- [x] Slice 1 (#729)
- [x] Slice 2 (#730): `queue.rs` (jobs, claim, dedupe, requeue, finalize), `run_drain.rs` (holder, `--queue`, `cdamux run drain [--job]`), `locks` projection (`proj locks`); `lib/queue.sh` and `orch-lock-retry.sh` untouched
- [x] Slice 3 (#731)
- [x] Slice 4 (#732): `contention_across_run_and_merge_on_one_repo` in `merge_cli.rs`; ADR-032 and ADR-016 accepted, ADR-020 / ADR-002 / ADR-031 notes; `cdamux/docs/merge.md`, `run.md`, `events.md`

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The only path that writes `main` (risk H) | Tests first; shared scenario table run against both `merge-lock.sh` and `cdamux merge`; allowlist checked on PR files and worktree diff |
| Bash and Rust holders race on the same lock files | Same files and flock semantics; cross-engine tests in both directions |
| `flock(1)` absent on stock macOS | Rust calls `flock(2)` directly (no perl helper); the mkdir + owner-pid fallback of the run lock is kept and tested |
| Queue drain needed a detached waiter | Drain is a command called by the scheduler; bounded 14 400 s wait kept |
| Slice 3 passes 1 500 lines | One split point: the #718 rebase path in its own PR, asked to the maintainer |
| `gh` behaviour drifts (`rebaseMergeAllowed`, `mergeable`) | A `gh` stub that really rebase-merges into a bare origin, as `test_merge_freshness.sh` does |

## Test plan

- [x] Slice 1: `test_lock.sh`, `test_lock_fd_leak.sh`; bash holder vs Rust and the reverse.
- [x] Slice 2: `test_lock_queue.sh` (86 assertions), `test_lock_retry.sh`; rebuild `proj locks` from an empty cache. Translated to `queue_tests.rs`, `run_drain_tests.rs` and `tests/run_queue_cli.rs`; the bash suites stay (they run the real `orch.sh` holders).
- [x] Slice 3: `test_meta_merge.sh`, `test_merge_lock_rebase.sh`, `test_merge_lock_reconcile.sh`, `test_merge_freshness.sh`; scenario table against `merge-lock.sh`.
- [x] Slice 4: contention acceptance on a fixture repo and bare origin.

## Verification

- [x] `bash scripts/verify.sh` on every slice
- [x] ADR-032 and ADR-016 accepted on slice 4; ADR-020 marked superseded in part (queue), ADR-002 noted as amended
