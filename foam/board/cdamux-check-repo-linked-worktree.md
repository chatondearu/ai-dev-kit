---
title: "fix(cdamux): check_repo refuses every linked worktree (config --worktree)"
status: in-review
priority: P1
updated: 2026-12-22
---

## Goal

`git config --worktree --list` fails in a linked worktree unless
`extensions.worktreeConfig` is on and `config.worktree` exists, so `check_repo`
refused every linked worktree: `cdamux run --mode pr-fix` blocked with
"head unreadable: repo config could not be read", and `cdamux worker
push|fetch|pr-create` share the check (ADR-019).

## Acceptance

- [x] The worktree scope is read only when git reads it (extension on, file present).
- [x] Unsafe keys and unreadable config still refuse, in every scope git reads.
- [x] Test on a real linked worktree (check, push, fetch).
