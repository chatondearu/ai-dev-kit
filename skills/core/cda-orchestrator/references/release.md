# Release (integration branch → production branch)

For a repo that releases by moving `main` to a commit of `dev` (use the repo's
own branch names; its own release doc wins). `cdamux merge` is not the path: it
rebases, GitHub refuses a rebase merge above 100 commits, and rewritten commits
make the branches diverge. A release is a **fast-forward** of `main`.

1. Release notes, changelog and version bump land on `dev` first, as a normal PR.
2. Fetch. Pin the release commit `<sha>` on `origin/dev`, with green checks.
   `git merge-base --is-ancestor origin/main <sha>` must succeed. If it fails,
   `main` has commits `dev` lacks: stop and ask the maintainer (how to
   back-merge, and who resolves conflicts). Never force.
3. Independent review of `origin/main..<sha>` (a range, so not
   `--mode review`): a `cdamux worker spawn <name>-review --tier large` worker
   that wrote none of it, read-only, following `cda-review`.
4. Ask the maintainer, naming `<sha>`, the commit count, the review verdict and
   that this **deploys production**. Silence or "PRs approved" is not a GO.
5. On GO the maintainer runs, or orders you to run for that `<sha>`:
   `git push origin <sha>:refs/heads/main`. No force flag. A rejection (not a
   fast-forward, branch protection) goes back to the maintainer.
6. Verify: `origin/main` is `<sha>`, the deploy succeeded (the project's own
   check: workflow run, health endpoint, version), and `origin/main` is still an
   ancestor of `origin/dev`, so no back-merge is pending. Report all three.
