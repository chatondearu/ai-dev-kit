---
title: "fix(cda-dev): review gate counts a reviewer denied verify as changes_requested"
status: in-progress
priority: P1
updated: 2026-12-20
github_issue: 785
---

## Goal

A reviewer can run verify and tests, and a review that ends without a verdict is a review error (blocked, no fix iteration), never `changes_requested`. False negatives seen on #775 (#696) and #780 (#677).

Fast lane: `## Agent Brief` comment on [#785](https://github.com/chatondearu/ai-dev-kit/issues/785). ADRs: [[../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] (amend decision 1), [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] (so #750 keeps the rule).

## Rule

- No verdict, or a stale-sha verdict (ADR-033 decision 1 counts it as missing), is an `error` verdict: blocked, no fix iteration, `ORCH_REVIEW_FAIL` set to the error reason. Only an explicit `changes_requested` verdict starts the fix hop.
- `orch_review_run` returning early with `return 1` because there is no review dir stays `changes_requested`: no reviewer ran, so there is no review error to report.

## Overlap

- [[750-review-task-kind|#750]]: its brief and card still say "no verdict = changes_requested". Update the #750 brief, and add the error-verdict acceptance line to card 750. The durable Rust test lives in #750.
- [[762-parity-acceptance-adr-033|#762]] also amends ADR-006 and accepts ADR-033 at the same spot. Conflict order: #785 lands first; #762 keeps the `error` wording (note added on card 762).
- #785 patches `orch.sh`, which the #760/#767 shims then delete. Its `test_loop.sh` cases die with it.

## Acceptance

- [ ] PR names the exact denied command from the #696/#677 reviewer transcripts (or why it could not be found).
- [ ] `test_loop.sh`: no verdict and `error` verdict → error code; `changes_requested` → 1; `approved` → 0.
- [ ] Gate test: error code runs no fix iteration and sets `ORCH_REVIEW_FAIL` to the error reason.
- [ ] `test_agents.sh`: reviewer settings allow `bash scripts/verify.sh` and `cargo test --manifest-path cdamux/Cargo.toml`.
- [ ] Card 750 has the error-verdict acceptance line; card 762 has the conflict-order note.
- [ ] ADR-006 amendment in the diff; ADR-033 decision 1 says a missing or stale-sha verdict is an `error` verdict; `reviewer.md` no longer says a missing verdict counts as `changes_requested`.
- [ ] `bash scripts/verify.sh` green.
