---
title: "test(cdamux): tests must be hermetic under load and under an orch session"
status: in-review
priority: P1
updated: 2026-12-22
---

## Goal

cdamux tests give the same result on a loaded host and inside an orch session as
they do alone. Part of #681. Root-cause table: issue body. The ETXTBSY race is
tracked in #599 and is out of scope here.

GitHub issue: #969. Reconcile must not move this card to `done` until the pending
acceptance runs pass, so `github_issue: 969` is left out of the frontmatter (merged
PR #970 closes #969). Restore that line once they pass.

Note: blocker #972 was merging when this card moved to `ready`; check it is merged before starting.

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681]] · brief: issue body

## Acceptance

- [x] A shared helper strips `ORCH_*`, `CDAMUX_*` and `CDA_*` from every `Command` spawned by `cdamux-cli` tests, and a guard test fails if a test spawns without it. (All crates; `CDAMUX_HOME` and `CDAMUX_UPDATE_SNAPSHOTS` are kept on purpose.)
- [x] `rename_json_tmux` and `run_cli` `dry_run_prints_the_resolved_plan_and_spawns_nothing` are fixed or isolated (own tmux socket and tmp dir). (`run_cli`: `ORCH_*` leak. `rename_json_tmux`: most likely ETXTBSY on its fake `tmux`, reproduced by a stress loop on its sandbox, not on the original failure.)
- [ ] `cargo test` passes 10 times under `ORCH_VERIFY_TRUST=untrusted ORCH_MAX_PARALLEL=1`, and with 3 verifies in parallel.
- [ ] Any test still flaky is listed in a follow-up issue.
