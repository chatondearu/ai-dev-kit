---
title: "fix(cdamux): pr-fix fails when the PR branch is checked out in another worktree"
status: ready
priority: P1
updated: 2026-12-23
github_issue: 1034
---

## Goal

`cdamux run --mode pr-fix --pr N` works when the PR branch is already checked out in another worktree.

## Evidence

Seen in a consumer project and in this repo. Read from code on main at 6f03eada: `cdamux/crates/cdamux-core/src/run_pr_fix_host.rs` (`checkout`).

- An issue run keeps its worktree by default, so `gh pr checkout` fails for a PR opened by `cdamux run`.
- The fallback checks out `orch/pr-N`, and the next check refuses any branch but the PR head ref. The fallback can never succeed.
- The refused `pr-N-fix` worktree stays, and an existing path skips the checkout, so the next run fails the same way.

## Acceptance

- [ ] pr-fix on a PR whose branch is checked out in the kept worktree of its issue run fixes and publishes to the PR head ref, or refuses before creating a worktree and names the worktree that holds the branch.
- [ ] Uncommitted work in the other worktree is never touched.
- [ ] A leftover `pr-N-fix` worktree on the wrong branch does not block the next run.
- [ ] Publishing stays limited to the PR head ref, with the diverged-head check.
- [ ] One test per case; `bash scripts/verify.sh` green.

Other pr-fix gaps: [[orch-prfix-and-guard-gaps]].
