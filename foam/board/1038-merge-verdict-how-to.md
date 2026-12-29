---
title: "feat(cdamux): a review verdict for every cdamux merge"
status: in-review
priority: P2
updated: 2026-12-29
github_issue: 1038
---

## Goal

Every `cdamux merge` needs an `approved` or `skipped` review verdict for the PR head, and a PR no
run opened has a way to get one. Maintainer's choice: option 1, recorded in
[[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] (amendment 2026-12-29).

## Evidence

Field report 2026-12-23 (cdamux 0.1.0), checked on main at 6f03eada (read from code).

- Only the review gate of `cdamux run` (`run_review.rs`) wrote a `review.verdict`.
- The refusal (`no review verdict for PR #N`) did not say how to record one.
- `--allow-paths any` read no verdict, so code PRs of spawned writers merged unchecked.
- `cdamux log append` accepted a hand-written verdict.

## Acceptance

- [x] `cdamux run --mode review --pr N` records the verdict; no fix step.
- [x] The verdict check runs with `--allow-paths any` too; missing, stale and `changes_requested` refuse (test).
- [x] `--no-verdict "<reason>"` overrides, is logged, and is refused to workers (test).
- [x] The merge's own clean rebase carries the verdict over (test).
- [x] `cdamux log append` refuses `review.verdict` (test).
- [x] The refusal text and `cdamux merge --help` name the way to get a verdict.
- [x] A small foam-only PR opened outside `cdamux run` merges without `--allow-paths any` (test).
- [x] `cda-orchestrator` uses the review mode instead of a reviewer worker.
- [x] `bash scripts/verify.sh` green.

Out of scope: recording a spawned reviewer's answer, GitHub-side rules.

Related: #668 (bash gate).
