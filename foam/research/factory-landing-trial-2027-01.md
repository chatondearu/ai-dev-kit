# Landing trial: fast-forward or GitHub rebase merge (2027-01-01)

Slice 0.5 of [[../plans/PLAN-factory-throughput|the factory plan]]; settles D15 and answers part of
[[../board/1032-signed-commits-on-main|1032]]. Run on a private throwaway repository on a free
plan, with one trivial `push` + `pull_request` workflow.

## Recommendation

**Fast-forward the verified commits** (D15 as proposed). The commits that were checked are the
commits that land, signatures stay, and the push is refused if the default branch moved.

It cannot be used, or needs something else first:

- when a PR branch cannot be updated to the commit that lands: the PR then stays open;
- when the host may not push to the default branch. **Whether a protected branch accepts it was
  not tested** (see below), and that must be tried before building the train (4.1);
- without amending [[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]], which has GitHub
  perform the merge.

## Per method

Each method landed three stacked PRs (a, b, c), all with the default branch as base. Commits a
and c were signed, b was not.

| | Fast-forward | One rebase merge per PR |
| - | ------------ | ----------------------- |
| Commit ids | unchanged (`c5f9d7c` `727abde` `7dd027f`) | all new (`ae239f7` → `78242ba`, `5fd880c` → `f614cce`, `77e225b` → `c8c4386`) |
| Signatures | kept: a, c verified; b unsigned | a and c lose theirs: all three unsigned |
| PR state | three merged by one push | three merged, one call each; b and c needed no rebase by hand |
| Issue closing | closed, from the PR body and from a commit message | same |
| CI on the default branch | one run, for the tip; a and b keep the checks of their branch | one run per landed commit |
| Landed tree | the verified commits themselves | same tree as the verified tip |
| Default branch moved after verify | refused (`non-fast-forward`) | **merged anyway; landed tree differs from the verified one** |

`--match-head-commit` only pins the PR head, not the base: with rebase merge, nothing on GitHub's
side stops an unverified combination from landing.

## Base other than the default branch

Both methods: the PR is marked merged, **its issue stays open**, CI runs on that branch. Same
differences as above for commit ids and signatures.

## Stacked PR left behind

A fourth PR based on the branch of a stayed open after a landed, with either method. Deleting
that branch with git **closed** it instead of moving it to the default branch. Change the base of
such a PR before deleting the branch.

## Landed copy, PR branch not updated

A commit rebased locally and fast-forwarded to the default branch, while its PR branch still held
the original: **the PR stayed open**. So a train that rebases must update each PR branch first.

## Branch protection

Not tested. GitHub answered `HTTP 403: Upgrade to GitHub Pro or make this repository public to
enable this feature`, so required checks, required PR, linear history and required signatures are
unknown for both methods.

## Not covered

- Branch protection and rulesets, as above.
- The train's exact sequence: rebase, update the PR branch with a lease, then fast-forward at
  once. The trial's branches were already stacked, and the not-updated case was tried alone.
- Conflicts, PRs from forks, merge queues, auto-merge, squash.
- Deleting a base branch from the web page or with `gh pr merge --delete-branch`.
- Commits from sandboxed workers are unsigned: fast-forward keeps a signature, it does not add
  one (D17).
