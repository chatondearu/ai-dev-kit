# PRD-680 — `cdamux merge`, run lock and job queue

- **Status**: shipped (slices #729–#732; ADR-032 and ADR-016 accepted 2026-12-21)
- **GitHub**: [#680](https://github.com/chatondearu/ai-dev-kit/issues/680)
- **Date**: 2026-12-19
- **Tags**: #product #cdamux #autonomy

## Problem

The only path that writes the default branch, the per-repo run lock and the job queue are bash (`merge-lock.sh`, `lib/meta.sh`, `lib/lock.sh`, `lib/queue.sh`, `orch-lock-retry.sh`: about 1 000 lines and about 2 000 lines of tests). Two engines cannot be safe against each other until the locks are one module, and the queue today needs a detached waiter process. ADR-016 (foam-first kanban, meta auto-merge) is still `proposed` because its merger is a script. Source: [[../../research/system-audit-2026-12-18|system audit]] §7 rows 19–21, §9 slice 8.

## Goals

- [ ] `cdamux run` takes the per-repo run lock and exits 75 when it is held, sharing lock files with `orch.sh`.
- [ ] A held lock queues the job for the holder; the drain is a command (`cdamux run drain`), not a daemon; requesters still get their lines.
- [ ] `cdamux merge <repo> <n>` is the one command that writes `main`: ADR-016 allowlist on PR files and worktree diff, merge lock, refuse when behind or rebase as `merge-lock.sh` does, exit 0/1/2/75.
- [ ] Tests are ported first; the behaviour of #717 / PR #718 (auto-rebase of a clean BEHIND PR, merged in bash) is part of the port, not new design.
- [ ] ADR-016 accepted with `cdamux merge` as the merger; ADR-020 decision 4 and its 2026-12-11 queue amendment ported (superseded in part); ADR-002 "one run at a time" amended, not superseded.

## Non-goals

- Review verdict gate on merge (#668), PR watching, pr-fix, gate-batch, `--watch` (epic #681).
- `merge-lock.sh` and `orch-lock-retry.sh` as shims, skill command rewrites, script deletion (epics #681, #682).
- Any widening of the ADR-016 allowlist (`foam/features/**` stays outside it).
- Workers merging: they never merge (AGENTS.md, ADR-016).

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Orchestrator | Runs `cdamux merge R N` for a named PR; gets exit 75 when another merge holds the lock and waits |
| Owner | Starts a second run on a busy repo and sees "queued for run X", not a duplicate worker |
| Meta PR (foam only) | Merges without a human when verify, review and checks are green and the diff is inside the allowlist |
| Maintainer | Reads one lock module for run, merge and heavy slots |

## Requirements

### Functional

- [ ] Decisions of [[../../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]] hold as written.
- [ ] Review before merge stays with the bash caller until epic #681 (ADR-032 decision 7); `cdamux merge` is not a review gate.
- [ ] Exit codes: run lock held 75; merge 0 merged, 1 refused, 2 usage, 75 merge lock held.
- [ ] Contract kept: `.orch/orch.lock` (+ `.run`), `.orch/merge.lock`, `.orch/queue/` layout, `orch: allow-no-checks` marker, `ORCH_MERGE_LOCK_WAIT`, `ORCH_QUEUE_ENV_KEYS` allowlist.
- [ ] A bash holder and a Rust holder exclude each other, and drain each other's queue.

### Non-functional

- [ ] The merge path is test-first: the bash cases (`test_meta_merge`, `test_merge_lock_rebase`, `test_merge_lock_reconcile`, `test_merge_freshness`, `test_lock_queue`) are translated before the code.
- [ ] Appends are fail-open (ADR-027); a refusal is never silent.
- [ ] No daemon: the drain is invoked by the scheduler.

## Related project memory

- ADRs: [[../../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]], [[../../decisions/ADR-016-foam-first-kanban|ADR-016]], [[../../decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]], [[../../decisions/ADR-020-orch-run-liveness|ADR-020]] (decision 4, amendment 2026-12-11), [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../../decisions/ADR-031-cdamux-run|ADR-031]]
- PRDs: [[PRD-679-cdamux-run-core|PRD-679]], [[PRD-549-orch-lock-queue|PRD-549]]
- Research: [[../../research/system-audit-2026-12-18|system-audit-2026-12-18]]

## Open questions

1. Whether `--allow-paths` (named in audit §7 row 21) is needed: planned default is to add it only if a bash caller needs it; settled in slice #731.
2. Whether the merge slice (#731) must split the rebase path: planned default is one PR, split if it passes about 1 500 lines.

## Success metrics

- Every translated lock, queue and merge case passes, and `merge-lock.sh` and `cdamux merge` agree on exit code and refusal text for a shared scenario table.
- Two engines on one repo never run two workers for the same issue.

## Implementation pointer

[[../plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680]] — slices #729–#732.
