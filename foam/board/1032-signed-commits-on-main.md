---
title: "feat(cdamux): keep commits signed on main when merging"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1032
---

## Goal

Commits landed on `main` by `cdamux merge` are signed with the maintainer's SSH key and show Verified.

## Notes

Postponed by the maintainer (2026-12-23): we do without signing for now.

Finding: 0 of the last 30 commits on `main` are signed, although commit signing is configured. GitHub's rebase merge rewrites the commits and drops their signatures.

Option A (chosen direction, not implemented): sign on the host at merge time. Rebase the PR head on `origin/main`, re-sign each commit with the user's git signing config, update `main` fast-forward only. Keep every pre-merge guard; never force-update `main`; the sandbox never gets the key or the agent. Needs an ADR amending [[../decisions/ADR-016-foam-first-kanban|ADR-016]] and [[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]].

## Open questions

- No key or agent while signing is configured: fail closed (suggested) or fall back to today's merge?
- PR state on GitHub: does lease-updating the PR branch with the signed commits, then fast-forwarding `main` to the same sha, mark it merged? Check on a scratch repo, with issue auto-close, board reconcile and branch cleanup.
- May automatic merges (`cdamux run`, reconcile) sign through the agent without a prompt?
- Effect of branch protection and rulesets on `main` (not read yet).
- Race when `main` moves between rebase and update.
- Repos without signing configured keep today's behaviour; author and committer preserved.
- The public key must be registered on GitHub as a signing key.
