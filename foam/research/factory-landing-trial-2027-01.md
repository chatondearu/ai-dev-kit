# Landing trial: fast-forward or GitHub rebase merge (2027-01-01)

Slice 0.5 of [[../plans/PLAN-factory-throughput|the factory plan]]; informs D15 (the decision
is the maintainer's) and answers part of [[../board/1032-signed-commits-on-main|1032]]. Two
throwaway repositories on a free plan, both deleted since, with one trivial `push` +
`pull_request` workflow: a private one for the methods, a public one for branch protection.

## Recommendation

**Fast-forward the verified commits (D15 as proposed).** The protection `main` has today accepts
that push from an admin, with no bypass, and so did every stricter case tried with green checks
and signed commits. The commits that were checked are the commits that land, signatures stay,
and the push is refused if the default branch moved.

Conditions:

- Keep admins **without a bypass**: none is needed, and with one an unchecked commit with no PR
  was accepted.
- Each PR branch must hold the commit that lands, else the PR stays open.
- `cdamux` must check the gate itself: do not count on GitHub to hold back a PR that is not
  ready (see "Branch protection").
- If required signatures are ever turned on, unsigned commits can be landed by neither method.
- [[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]] has GitHub perform the merge: amend
  it first.

[[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] decision 3 (`main` requires a PR
and refuses force pushes) and the branch protection of
[[../decisions/ADR-016-foam-first-kanban|ADR-016]] (amendment 2026-11-23) can stay: a direct
push of a commit with no PR was refused in every case without a bypass.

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

Status of `main` on 2027-01-01, as read by the orchestrator (not re-read by the author of this
note): classic protection with a PR required (0 approvals), strict status checks with no check
listed, enforced for admins, no force push; linear history and required signatures off; no
ruleset. Case 1 copies it. The private repository could not be protected (`HTTP 403`, free
plan).

Each case: fast-forward of two stacked PRs with green checks, then a rebase merge of one more
PR, then a direct push of a commit with no PR and no check. The pusher is an admin.

| Case | Protection on the default branch | Fast-forward | Rebase merge | No PR |
| ---- | -------------------------------- | ------------ | ------------ | ----- |
| 1 | classic: PR required, strict, no check listed, admins too | accepted | merged | refused |
| 2 | 1 + required check `ci` | accepted | merged | refused |
| 3 | 2 + linear history | accepted | **refused** once | refused |
| 4 | 3 + required signatures, all commits signed | accepted | **refused** | refused |
| 4b | same, one unsigned commit in the chain | **refused** | **refused** | refused |
| 5 | ruleset (PR, check `ci`, no force), no bypass | accepted | merged | refused |
| 6 | same ruleset, admins may bypass | accepted | merged | **accepted** |

- Accepted fast-forwards: both PRs marked merged, ids unchanged, signatures verified.
- Rebase merges that passed: the landed commit is unsigned.
- Rebase merge with required signatures: `Rebase merges cannot be automatically signed by
  GitHub`, even for a signed PR.
- Case 3, rebase merge: `the base branch policy prohibits the merge`, and the PR read `CLEAN`
  15 seconds later. Cause not established (a check still pending would fit); not retried.
- Case 4b: `Commits must have verified signatures`; both PRs stayed open.
- Cases 3 and 5: the first PR read `BLOCKED` just before the fast-forward, which was accepted
  and marked it merged. Why was not established.

## Not covered

- A fast-forward whose PRs have a failing or pending required check, on the tip or on an
  intermediate commit. Only the commit with no PR was refused for its missing check.
- Required approvals above 0, and the strict "up to date" rule on its own.
- The train's exact sequence: rebase, update the PR branch with a lease, then fast-forward at
  once. The trial's branches were already stacked, and the not-updated case was tried alone.
  With a required check, the new tip presumably needs its run first.
- Conflicts, PRs from forks, merge queues, auto-merge, squash.
- Deleting a base branch from the web page or with `gh pr merge --delete-branch`.
- Commits from sandboxed workers are unsigned: fast-forward keeps a signature, it does not add
  one (D17).
