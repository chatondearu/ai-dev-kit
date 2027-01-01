---
title: "fix(cdamux): a head whose checks are all skipped is not green"
status: backlog
priority: P1
updated: 2027-01-01
---

## Goal

`cdamux merge` does not land a head on which no check passed. Today `classify_checks` in
`cdamux/crates/cdamux-core/src/merge.rs` counts the `skipping` bucket (skipped or neutral) as
finished, so a head with only such checks is green, without `allow-no-checks`. `checks_green` in
`run_pr_fix_host.rs` does the same. `pr_watch.rs` does not: it keeps such a head pending
([[pr-watch-skipping-check]]). Read in the code and its unit test, not reproduced on GitHub.

Follow-up of [[../plans/PLAN-factory-throughput|PLAN]] slice 0.7.

## Acceptance

- [ ] A head with only skipped or neutral checks is read as a head without checks: refused by
      `cdamux merge`, unless the repo opts in with `allow-no-checks`, one test each
- [ ] Passed checks plus skipped ones stay green
- [ ] pr-fix gives the same answer, with a test
- [ ] `cdamux/docs/merge.md` describes it
- [ ] `bash scripts/verify.sh` green
