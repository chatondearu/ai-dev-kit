---
title: "fix(cda-dev): review gate counts a reviewer denied verify as changes_requested"
status: ready
priority: P1
updated: 2026-12-20
github_issue: 785
---

## Goal

A reviewer can run verify and tests, and a review that ends without a verdict is a review error (blocked, no fix iteration), never `changes_requested`. False negatives seen on #775 (#696) and #780 (#677).

Fast lane: `## Agent Brief` comment on [#785](https://github.com/chatondearu/ai-dev-kit/issues/785). ADRs: [[../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] (amend decision 1), [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] (so #750 keeps the rule).

## Acceptance

- [ ] PR names the exact denied command from the #696/#677 reviewer transcripts (or why it could not be found).
- [ ] `test_loop.sh`: no verdict and `error` verdict → error code; `changes_requested` → 1; `approved` → 0.
- [ ] Gate test: error code runs no fix iteration and sets `ORCH_REVIEW_FAIL` to the error reason.
- [ ] `test_agents.sh`: reviewer settings allow `bash scripts/verify.sh` and `cargo test --manifest-path cdamux/Cargo.toml`.
- [ ] ADR-006 amendment and ADR-033 sentence in the diff; `reviewer.md` no longer says a missing verdict counts as `changes_requested`.
- [ ] `bash scripts/verify.sh` green.
