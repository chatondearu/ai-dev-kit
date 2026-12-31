# Merge and cleanup

## Done → ready to merge

**Pre-merge rule** — the same one `cdamux run` applies before its own merges
and `cdamux merge` enforces. A PR is "ready to
merge" only when all of these hold:

1. Resolve the repo's **default branch** — never assume `main`:
   `gh repo view --json defaultBranchRef -q .defaultBranchRef.name`.
2. `git fetch origin <default>`. If the PR head does not contain
   `origin/<default>` (`git merge-base --is-ancestor origin/<default> <head>`
   fails, or `gh pr view --json mergeStateStatus` says `BEHIND`), the PR is
   **not** ready as is. `cdamux merge` rebases a clean behind PR itself;
   when it refuses (conflict, red verify, fork), its worker rebases on
   `origin/<default>`, re-runs the repo verify and pushes with a lease
   (`git push --force-with-lease=refs/heads/<own>:<remote head before the rebase> origin HEAD:refs/heads/<own>`).
   Always rebase, never merge: never ask a worker to merge the default branch
   into a PR branch (the merge commit blocks the rebase merge). A sibling merge
   makes every other open PR behind.
3. `gh pr view --json mergeable`: `MERGEABLE` only. `UNKNOWN` → wait and ask
   again; never report `UNKNOWN` as ready.
4. Merge method is **rebase** (`gh pr merge --rebase`), no fallback: if the
   repo disallows rebase merges, say so instead of offering another method.
5. One merge at a time per repo.

## Merge (ADR-016)

When the maintainer names the PR ("merge 41 and 42"), you
run, one PR at a time:

```bash
cdamux merge --repo <repo> --allow-paths any <N>
```

A rebase, its verify and CI can outlast your client's command limit: add
`--background`. It returns at once (exit 0 = started, not merged) and you get one
message from `merge-pr<N>`: `done` = merged, `error` = not merged or interrupted,
with the reason; `ref` is the log. Report nothing as merged before that message,
and start the next PR after it.

`--allow-paths any` is the maintainer's order: without it only ADR-016 foam paths
merge. Every merge needs an `approved` or `skipped` review verdict for the PR head,
this one too: none, stale or `changes_requested` → [review](review.md), not a
workaround. `simplify` → the maintainer, not another review. `--no-verdict "<reason>"` merges without one, only when the maintainer
says so for that PR; it is logged, and refused to workers. Under the lock `cdamux run` holds for its own merges it fetches, rebases a PR that is
only behind `origin/<base>` (temp worktree, light verify, leased update, wait for
`MERGEABLE` on the new head), refuses repos without rebase merges and
non-`MERGEABLE` PRs, then runs
`gh pr merge --rebase --match-head-commit <head>`. Exit 75 = lock still
held: wait, then retry. A refusal → say why; a PR whose rebase conflicts or whose
light verify is red goes back to its worker (or `pr-fix`). Never `gh pr merge` directly, never a merge worker, never
a merge the maintainer did not order by PR number. "Approved and green" is not
an order.

## Killing workers

`cdamux worker kill <name>` is permanent: session gone, state finalized, never
respawned by `restore`. The branch stays; `cdamux worker clean` later removes a
killed worker's worktree only when nothing is lost (ADR-017). Killing is a
duty, done in the turn that learns the fact:

| Worker | Kill when |
| ------ | --------- |
| Release reviewer | At its `done` |
| Planner, research, retro | At its `done`, once the head of its report is read |
| Writer with a PR | The turn that learns the PR is merged or closed |
| Live operation | When the operation is declared finished and its runbook is written |
| Project orchestrator | When its batch is done and its workers are killed (maintainer: `--orchestrator`) |

`cdamux worker reap [--dry-run]` does it in one call, for your live and dormant
workers. It kills:

- a worker whose PRs are all merged or closed, if it is `done`, dormant, or
  `idle` / `error` and quiet for 10 min;
- a `done` worker with no PR and nothing unmerged (reviewer, planner, research).

It keeps the rest and says why. A blocked worker is listed with its open ask:
answer it, or ask the maintainer. `worker kill` refuses a working or blocked
worker: ask the maintainer. Fold the kills into your next digest ("killed 6
finished workers"); no turn of prose for them.
