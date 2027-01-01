# Landing trial: fast-forward or GitHub rebase merge (2027-01-01)

Slice 0.5 of [[../plans/PLAN-factory-throughput|the factory plan]]; informs D15, **open until
branch protection is tested**, and answers part of
[[../board/1032-signed-commits-on-main|1032]]. Run on a private throwaway repository on a free
plan, with one trivial `push` + `pull_request` workflow.

## Recommendation (conditional)

**Fast-forward the verified commits only if the protection of the default branch accepts that
push, or grants the host a bypass. Otherwise: one rebase merge per PR.** Without protection in
the way, fast-forward is the better method: the commits that were checked are the commits that
land, signatures stay, and the push is refused if the default branch moved. Whether a protected
branch accepts it **was not tested**; try it before D15 is accepted and the train (4.1) built.

Constraints on record:

- [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] decision 3 counts on `main`
  requiring a PR and refusing force pushes, as the backstop. A fast-forward is a direct push,
  which a PR-required rule is meant to refuse.
- [[../decisions/ADR-016-foam-first-kanban|ADR-016]], amendment 2026-11-23: the owner enables
  branch protection on this repo.
- [[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]] has GitHub perform the merge, so
  fast-forward needs it amended.

Status of `main` on 2027-01-01, as read by the orchestrator (not re-read by the author of this
note): classic branch protection with a PR required (0 approvals), strict status checks with no
check listed, enforced for admins, no force push; linear history and required signatures off; no
ruleset.

Fast-forward also cannot be used when a PR branch cannot be updated to the commit that lands:
the PR then stays open.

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
