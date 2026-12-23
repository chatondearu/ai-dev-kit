---
title: "docs(cdamux): say how a foam PR gets the review verdict cdamux merge needs"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1038
---

**Maintainer decision needed (merge gate)** before this card is `ready`.

## Goal

When `cdamux merge` refuses a foam PR for a missing or stale review verdict, the user knows how to get one.

## Evidence

Field report 2026-12-23 (cdamux 0.1.0), checked on main at 6f03eada (read from code).

- The default merge needs an `approved` or `skipped` `review.verdict` event for the PR head ([[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] decision 6). Only the review gate of `cdamux run` (`run_review.rs`) writes one, `skipped` included.
- The refusal (`no review verdict for PR #N`) and `cdamux merge --help` do not say how to record one. The help names `--allow-paths any`, which also lifts the path allowlist.
- `cdamux log append` accepts any event type, so a hand-written verdict would pass the gate. Undocumented, not marked as made by hand, not tested.

## Options (not chosen)

- **A. Document only.** Name the current ways in the refusal and the help. No gate change; `--allow-paths any` stays the way for a hand-opened PR.
- **B. Classify at merge.** `cdamux merge` applies the diff classes of `run_review.rs` itself and records `skipped` for a small foam-only diff. No reviewer for such a PR, as in a run today.
- **C. A review command.** For example `cdamux review --pr N`: runs the reviewer and records the verdict for the head.
- **D. A hand verdict.** An explicit command records who approved, refused to workers. Decide with it whether `log append` may still write `review.verdict`.

## Acceptance

- [ ] The maintainer's choice is recorded in ADR-033.
- [ ] The refusal text and `cdamux merge --help` name the accepted way to get a verdict.
- [ ] A small foam-only PR opened outside `cdamux run` merges by that way without `--allow-paths any` (test; not needed for A).
- [ ] A missing or stale verdict still refuses (test).
- [ ] `bash scripts/verify.sh` green.

Related: #668 (bash gate).
