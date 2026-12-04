# PLAN-471 — feat(orch): reconcile the board after a merge-lock merge

- **Status**: in progress
- **PRD**: [[../prd/PRD-459-orch-run-liveness|PRD-459]] (parent epic; this slice is ADR-016 §3b, not one of the five liveness children)
- **GitHub**: [#471](https://github.com/chatondearu/ai-dev-kit/issues/471)
- **Date**: 2026-12-04

## Summary

`orch.sh` calls `orch_board_reconcile` after a successful merge, once the merge
lock is released. `merge-lock.sh` is the maintainer path for the same lock and
the same rebase merge, and it returns without that call, so cards stay
`in-progress` or `in-review` until the next orch run. After a successful
`merge` subcommand, call the same helper once the lock is released.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] §3b | Reuse `orch_board_reconcile`. It no-ops when `ORCH_BOARD_RECONCILE=0` or the repo has no `foam/board`, and it never fails the caller. One try; a board PR left open is the next reconcile's job |
| [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] amendment | The merge lock is per repo. The reconcile foam PR takes that lock itself, so this process must already have released it |
| [[../prd/PRD-459-orch-run-liveness|PRD-459]] | Do not change merge-lock acquire, wait, or release. That non-goal is lock semantics, not this post-release call |

Do not violate accepted ADRs without superseding them. Record the new caller in ADR-016 §3b; do not add a second reconcile.

## Scope

### In scope

- `merge` subcommand, success only: call `orch_board_reconcile` once for that repo after the lock is released
- Refused merge (exit 1), lock still held (exit 75), and `merge-lock.sh -- CMD` do not call it
- Merge exit status stays 0 when reconcile prints a warning or its command fails
- ADR-016 §3b Callers names this path
- A test on that seam

### Out of scope

- Merge-lock acquire, wait, and release
- #463 and #464
- Copying `orch_board_reconcile` or changing when `orch.sh` calls it
- Opening or merging the board PR by hand

## Technical approach

Keep the existing helper. `orch.sh` releases the merge lock inside the merge,
then calls `orch_board_reconcile`. Do the same here: release, then call, and
only when the `merge` subcommand merged the pull request. The `-- CMD` form
only holds the lock for an arbitrary command; it is not a merge.

## Tasks

- [x] A successful `merge` calls `orch_board_reconcile` once for the repo, and the merge lock is already released when that call starts
- [x] A refused merge does not call it, and the process still exits 1
- [x] Exit 75 (lock still held) does not call it
- [x] `merge-lock.sh -- CMD` does not call it
- [x] When reconcile exits non-zero, a successful merge still exits 0
- [x] `ORCH_BOARD_RECONCILE=0` and a repo without `foam/board` do not run a reconcile
- [x] ADR-016 §3b Callers includes `merge-lock.sh` after a successful merge, after the lock is released

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Reconcile runs while this process still holds `.orch/merge.lock`, so the board PR cannot self-merge | Release first, then call, matching `orch.sh` |
| `set -e` turns a reconcile warning into a failed merge after GitHub already merged | The helper returns success; the caller must not change the merge exit status if the call still errors |
| A second reconcile implementation drifts from orch | Call `orch_board_reconcile` only |

## Test plan

Seam: the `merge` subcommand's decision to invoke `orch_board_reconcile`, observed after the lock is free.

- [x] Successful merge: the helper runs once, and this process does not hold the merge lock during that call
- [x] Refused merge (behind the base): the helper does not run; exit status is 1
- [x] `merge-lock.sh -- CMD`: the helper does not run
- [x] Helper exits non-zero: `merge-lock.sh` still exits 0

## Verification

- [x] `bash scripts/verify.sh`
- [x] ADR-016 §3b Callers matches the new path
