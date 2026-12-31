# ADR-032 — `cdamux merge`, run lock and job queue

- **Status**: accepted (2026-12-21, epic #680 closed by #732; amended 2026-12-31: secret check at merge, see the last amendment)
- **Date**: 2026-12-19
- **Tags**: #architecture #cdamux #autonomy #security
- **Supersedes in part**: [[ADR-020-orch-run-liveness|ADR-020]] decision 4 and its amendment 2026-12-11 (exit 75 and the `.orch/queue/` job queue): kept and ported; the wait + one retry stays as the enqueue-failure fallback.
- **Amends**: [[ADR-002-orch-auto-and-fast-lane|ADR-002]] "one run at a time (`flock`)": same semantics, the implementation moves to the Rust lock module. ADR-002 has no queue; its fast-lane part is untouched.
- **Accepts**: [[ADR-016-foam-first-kanban|ADR-016]] with `cdamux merge` as the merger (done 2026-12-21, #732). Review is enforced as in decision 7.

## Context

The only path that writes the default branch (`merge-lock.sh`, `lib/meta.sh`), the per-repo run lock (`lib/lock.sh`) and the job queue (`lib/queue.sh`, `orch-lock-retry.sh`) are bash. The queue needs a detached drain waiter. ADR-016 stayed `proposed` because its merger is a script. [[ADR-031-cdamux-run|ADR-031]] moves the worker loop to `cdamux run`, which must then hold the same locks as `orch.sh` for the two engines to coexist.

## Decision

Planned 2026-12-19 from audit §7 rows 19–21:

1. **One lock module** for run and merge locks, on the same files as today (`.orch/orch.lock` + `.run`, `.orch/merge.lock`), flock semantics, owner-pid fallback, no inherited fds. Every transition is a `lock` event. A bash holder and a Rust holder exclude each other.
2. **`cdamux run` exits 75** when the run lock is held, with the holder's run id and the ADR-020 decision 4 notice (`lock held by run <id>`).
3. **Queue on 75, drain as a command.** A held lock queues the job (`queue` events; `.orch/queue/` stays as cache, same layout). `cdamux run drain` claims by rename, requeues stale claims, spawns into the holder's pool and relays the job's lines to its requester. No detached waiter; the scheduler calls the drain (bounded 14 400 s).
4. **`cdamux merge <repo> <n>`** is the only command that writes the default branch: ADR-016 allowlist checked on the GitHub PR files **and** the worktree diff, `gh pr merge --rebase --match-head-commit`, `rebaseMergeAllowed`, CI `none` only with the `allow-no-checks` marker, a PR behind the default branch rebased as `merge-lock.sh` does since #718 (or refused with `--no-rebase`), one board reconcile after the lock is released. Exit 0 merged, 1 refused, 2 usage, 75 lock held. Workers never merge.
5. **Test first.** The bash suites of lock, queue and merge are translated before the code; a shared scenario table must give `merge-lock.sh` and `cdamux merge` the same exit code and refusal text.
6. **No new policy.** The allowlist, timeouts and env names are ported as they are.
7. **Who enforces review before a merge.** Until epic #681 moves the review gate to Rust, `cdamux merge` checks the allowlist, the CI state and the lock, not the review verdict: the caller (`orch.sh` through `lib/meta.sh`, which checks the verdict before calling the merge) must have passed the review gate, as today. An orchestrator never calls `cdamux merge` on an unreviewed PR. Epic #681 adds the verdict check inside `cdamux merge`; the rule is the same once ADR-016 is accepted.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep merge in bash behind `cdamux` | The path that writes `main` stays outside the log and the tests of the engine |
| New lock files | Two engines would not exclude each other during the transition |
| Keep a detached drain waiter | A daemon to supervise; the scheduler already runs commands |
| Re-plan the #718 auto-rebase | Already merged and tested in bash; ported with its tests |

## Consequences

- **Positive**: one merger, one lock module, merges and queue visible as events; ADR-016 can be accepted.
- **Negative**: the merge port is risk H; file contracts must stay frozen until the bash scripts are gone (epic #682).
- **Constraint**: needs the log (#673) for the lock module and merge; the fold framework (#719) for the queue; `cdamux run` (#724) only for the exit-75 wiring and the drain.

## Amendment 2026-12-31: secret check at merge (D6)

[[ADR-028-effect-based-worker-boundary|ADR-028]] amendment 2026-12-31 ([[../plans/PLAN-factory-throughput|factory plan]], D6): `cdamux merge` also refuses a PR with a detected secret. This is an exception to decision 6 ("no new policy"). Implemented by slice 1.3 ([`cdamux/docs/secrets.md`](../../cdamux/docs/secrets.md)).

## References

- Issue [#680](https://github.com/chatondearu/ai-dev-kit/issues/680), plan [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680]], PRD [[../archive/prd/PRD-680-cdamux-merge-locks-queue|PRD-680]]
- `foam/research/system-audit-2026-12-18.md` §7 rows 19–21, §9
- `skills/core/cda-dev/scripts/{merge-lock.sh,orch-lock-retry.sh,lib/lock.sh,lib/queue.sh,lib/meta.sh}`
