# PLAN-681 — orch.sh parity (review, frontier, pr-fix, watch) and shim

- **Status**: draft (slices done; the epic stays open until #959, #960 and #961 are done)
- **PRD**: [[../prd/PRD-681-orch-parity-shim|PRD-681]]
- **GitHub**: [#681](https://github.com/chatondearu/ai-dev-kit/issues/681) — slices #750–#762
- **Date**: 2026-12-19

## Summary

Port the remaining bash behaviour into `cdamux run`, `cdamux merge` and `cdamux task|pr|board`, then turn the four entry scripts into shims and move every caller to `cdamux`. Design: audit §7 rows 13–18 and 22–25, Phase C of the path, roadmap slice 9.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | Proposed with this plan; accepted in slice #762; amends ADR-006, supersedes the ADR-002 poller in part, builds on ADR-015 decision 1 |
| [[../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] | Review gate fail-closed, one fix hop, verifier rules; review becomes a task kind tiered by diff class (amended in #762) |
| [[../decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] | Decision 1 (scope): `--watch` runs under the global orchestrator; not amended |
| [[../decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]] | Fast lane kept; poller superseded in part by `--watch`; run lock already amended by ADR-032 |
| [[../decisions/ADR-024-failure-class-and-tiers|ADR-024]] | `quality` = verify product failure or grounding verifier failure (§2); a review `changes_requested` is not a class: one fix hop, then `blocked` (ADR-006); the loop never raises the tier |
| [[../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]] | Decision 7: the verdict check enters `cdamux merge` in slice #757 |
| [[../decisions/ADR-029-task-graph|ADR-029]] / [[../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | `task.edge depends`, `task.create kind=review|verify|integrate`, `review.verdict`, `pr` events; single append path |
| [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Push and PR only through the worker helpers; pr-fix never merges |
| [[../decisions/ADR-016-foam-first-kanban|ADR-016]] | Allowlist and "workers never merge" unchanged; `foam/features/**` stays refused |
| [[../decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrapping in code or tests |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Rows 13–18, 22–25 of audit §7, the Phase C shims and the Phase C text rewrite of §8 (skills, prompts, routing, rules, `cdamux/docs`).
- Test-first translation of the bash suites named per slice; an end-to-end acceptance through `cdamux` and the shims.

### Out of scope

- Deleting scripts and tests, `doc/` and `docs/` rewrite, skill triage, foam diet (epic #682, [[PLAN-682-orch-removal-docs-sweep|PLAN-682]]).
- Editing `orch.sh` or `lib/*.sh` before the shim slice (#760).
- Fixing the open bash issues #664, #381, #600, #668 in bash: their Rust behaviour is covered by the slices.

## Technical approach

New in `cdamux-core`: `review.rs` and `grounding.rs` (task kinds on the loop of #724), `frontier.rs` (edges and readiness over the `tasks` projection), `pick.rs` (spec resolution), `pr_watch.rs` (CI, mergeable, head poll helper), `run/pr_fix.rs`, `run/gate_batch.rs`, `run/pipeline.rs` (chains verifier, review, CI, merge), `board.rs` reconcile, `watch.rs`. `cdamux-cli` adds `task pick|frontier`, `pr watch`, `board reconcile`, `run --mode pr-fix`, `run gate-batch`, `run --watch`. The shims are generated from one flag table. Contract kept: file names, env names, exit codes, markers.

## Slices

One PR each. "Blocked by" lists hard dependencies only; numbers of #720–#732 are from [[PLAN-679-cdamux-run-core|PLAN-679]] and [[PLAN-680-cdamux-merge-locks-queue|PLAN-680]], #677/#719 from the task graph and fold plans.

| Slice | Issue | Blocked by | Rows | Tasks |
| ----- | ----- | ---------- | ---- | ----- |
| 1 | #750 | #724, #725, #677 | 13 | Review task kind, `review.verdict`, tiered by diff class (50 lines or risk paths), fail closed |
| 2 | #751 | #724, #725, #677 | 14, 15 | Grounding verifier and integrator task kinds; verifier failure = class `quality` |
| 3 | #752 | #677, #724, #719 | 16 | Frontier: `Blocked by:` → `task.edge depends`, readiness, cross-repo, `task frontier` |
| 4 | #753 | #677, #724 | 17 | `cdamux task pick`: PLAN > Agent Brief > card Acceptance (also `Done when`), preflight |
| 5 | #754 | #724, #673 | 18 | `cdamux pr watch`: CI states, mergeable, head poll helper (#744), `pr` events |
| 6 | #755 | #724, #725, #720 | 22 | pr-fix mode: refusals, trusted feedback, untrusted verify, summary file (#715), never merges |
| 7 | #756 | #724, #720, #722 | 23 | gate-batch: integration branch, one gate, prefix bisect, canonical paths |
| 8 | #757 | #750, #751, #754, #730, #731 | — | Ship pipeline in `cdamux run`; verdict check bound to the head sha inside `cdamux merge` (#668 Rust side); owns the head-poll dedupe of #731 and #754 |
| 9 | #758 | #752, #753, #757, #730 | 24 | `cdamux run --watch` tick under the global orchestrator |
| 10 | #759 | #757, #731, #677 | 25 | `board reconcile`, progress, disk guard; `.orch/run` logs only |
| 11 | #760 | #755, #756, #757, #758, #759, #726, #730 | Phase C | Shims for `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh`, `orch-auto.sh`, plus `orch-cleanup.sh` (→ `cdamux run cleanup`) and `headless.sh` (→ `cdamux run --mode headless`) |
| 12 | #761 | #760 | §8 (lands before #764: both edit the `cda-dev` and `cda-kanban` skill text) | Skills, prompts, routing, rules and cdamux docs call `cdamux` |
| 13 | #762 | #760, #761, #732, #728 | — | End-to-end acceptance, ADR-033 accepted, ADR-006/015/002 changes |

Order when unblocked: 1 ∥ 2 ∥ 3 ∥ 4 ∥ 5 ∥ 6 ∥ 7 (disjoint modules; 3 and 4 touch the task projection read side, rebase on each other), then 8, then 9 ∥ 10, then 11, then 12, then 13. Slices 3, 4 and 5 wait only for #677/#724 and #673; everything else waits for the run core (#724, #725) and for #730/#731 from epic #680. #731 gets an addendum so its rebase port carries the head poll of #744.

Gaps found by the first attempt at slice 11 (2026-12-21), all blocking #760: [[PLAN-907-run-steer-blocked-by|#907]] (`.steer`, `Blocked by:`), [[PLAN-905-run-cleanup-headless|#905]] (`run cleanup`, headless), [[PLAN-906-run-flag-parity|#906]] (run flags). Suggested order 907 → 905 → 906: all three edit `cdamux-cli/src/main.rs`.

## Tasks

- [x] Slice 1 (#750)
- [x] Slice 2 (#751)
- [x] Slice 3 (#752)
- [x] Slice 4 (#753)
- [x] Slice 5 (#754)
- [x] Slice 6 (#755)
- [x] Slice 7 (#756)
- [x] Slice 8 (#757)
- [x] Slice 9 (#758)
- [x] Slice 10 (#759)
- [x] Slice 11 (#760)
- [x] Slice 12 (#761)
- [x] Slice 13 (#762)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Review tiering lets a risky small diff through | Risk paths override the line count; the path list is config with tests; skipped verdicts are events, so a digest shows what was not reviewed |
| The pipeline (slice 8) is large | Pre-split point: the verdict check in `cdamux merge` as its own PR |
| Shim and `cdamux` drift during the release | One flag table feeds both the shim and its test; no copy of old logic |
| Translated tests hang or fail on macOS | Hard timeout on every stub-agent test (#713), canonical paths (#711, #392) |
| Frontier cross-repo state unreachable | Waiting, never ready (fail closed) |
| Stacked PRs (open decision #282) | Waiting only, no auto-rebase; revisit after the decision |
| Two head polls (#731 port, #754 helper) | #757 (blocked by both) replaces the #731 copy with the #754 helper; no unowned follow-up |
| Callers outside the repo keep calling the scripts | Shims stay one release; the grep acceptance of #761 covers this repo only, noted in the release note of #762 |

## Test plan

- [ ] Slice 1: review cases of `test_loop.sh`, `test_verify_gate.sh`; diff-class table.
- [ ] Slice 2: `test_graph.sh` verifier/integrator, `test_integrator_worktree.sh`, `test_graph_plan*.sh`.
- [ ] Slice 3: `test_frontier.sh`; bash-vs-Rust fixture table.
- [ ] Slice 4: `test_resolve_context.sh`, card-brief cases; precedence table.
- [ ] Slice 5: `test_verify_ci.sh`, `test_pr_merged_midrun.sh` (with its timeout).
- [ ] Slice 6: `test_pr_fix_feedback.sh`, `test_pr_fix_gate.sh`, `test_pr_fix_graph_finish.sh`.
- [ ] Slice 7: `test_sprint_gate.sh` on macOS and Linux.
- [x] Slice 8: `test_meta_merge.sh` caller cases, end-to-end loop, verdict table.
- [ ] Slice 9: `test_orch_auto.sh`, five-card fixture, concurrent ticks.
- [ ] Slice 10: `test_progress.sh`, `test_merge_lock_reconcile.sh`, `test_orch_cleanup.sh`, disk guard.
- [ ] Slice 11 (#760, part 1; `orch.sh` is a separate issue): flag table, same-exit-code scenarios, shim-surface suites in `test_shim_flags.sh` for `merge-lock.sh`, `orch-auto.sh`, `orch-lock-retry.sh`, `orch-cleanup.sh`, `headless.sh`. Deleted bash suites and the Rust test that covers each:
  - `test_merge_lock_reconcile.sh` → `merge_cli.rs`: `a_successful_merge_reconciles_once_after_the_lock_is_released` (the post-merge `orch_board_reconcile` after the lock release), `a_refused_merge_a_cmd_and_a_held_lock_do_not_reconcile`, `a_failing_reconcile_is_a_warning_the_merge_stays_exit_0`, `reconcile_is_off_with_the_env_or_without_a_board`, `help_names_the_reconcile_the_allowlist_and_the_exit_codes`.
  - `test_orch_auto.sh` → `run_watch_cli.rs`: `without_an_agent_it_exits_2`, `once_dry_run_lists_the_eligible_ids_and_claims_nothing` (human label, open PR), `a_failed_lookup_starts_nothing` (fail closed), `a_foam_only_card_is_eligible_without_a_labels_lookup`; `run_watch.rs`: `two_concurrent_ticks_start_each_issue_once`. Not carried over by design: the 50-log cap (`cdamux run --watch` writes no `.orch/auto` logs) and exit 75 on a held lock (a tick queues its job for the holder).
  - `test_headless.sh` → `run_headless_cleanup_cli.rs`: `headless_dry_run_writes_the_prompt_and_runs_nothing`, `headless_usage_errors_exit_2`, `headless_run_passes_once_the_verifier_approves`.
  - `test_orch_cleanup.sh` → `run_headless_cleanup_cli.rs`: `cleanup_is_dry_run_by_default_then_applies`, `cleanup_takes_dry_run_and_apply_and_the_last_one_wins` (#961).
  - `test_lock_retry.sh` (#462 fallback) → `run_drain_tests.rs`: `a_failed_enqueue_waits_for_the_lock_then_runs_once`, `a_wait_that_ends_held_reports_and_stops_without_a_third_try`, `a_held_lock_exits_75_naming_the_holder_and_starts_no_worker`.
  - launcher and drain-waiter sections of `test_lock_queue.sh` → `run_drain_tests.rs`: `queue_flag_enqueues_for_the_holder_and_reports_to_the_requester`, `the_waiter_tells_the_requester_once_when_no_live_holder_remains_past_the_bound`, `the_waiter_does_not_expire_behind_a_live_holder`; `run_queue_cli.rs`: `queue_flag_queues_for_the_holder_and_a_drain_runs_the_job`.
- [x] Slice 11, part 2 (#950): `orch.sh` is a 37-line shim; its rows are in `test_shim_flags.sh` (every form found by grep in `skills/`, `doc/`, `cdamux/prompts/`). The bash suites that drove `orch.sh` end to end are deleted or cut to their library cases; what covers them:
  - `test_verify_gate.sh` §3-3e (review gate, allow-no-verify), `test_pr_merged_midrun.sh` ready-pickup stubs, `test_meta_merge.sh` orch.sh sections, `test_verify_levels.sh` §5 dry-run and §8 gate-once, `smoke_orch_dry.sh` → `run_cli.rs` (`a_fix_hop_and_the_open_pr_step_end_with_a_branch_a_green_verify_and_a_pr`, `an_open_blocker_holds_a_direct_run_and_starts_no_worker`), `run_flags_cli.rs` (`repeated_issue_runs_each_and_summarises`, `fail_fast_starts_no_issue_after_the_first_failure`, `graph_plan_needs_one_issue_and_a_file`, `sandbox_is_refused_with_exit_2`), `pr_watch_cli.rs`, `merge_cli.rs`. Corrected by #960/#961: the `verify-gate` run after review and the `orch: allow-no-verify` marker were not carried over by #950; they are now (`run_ship.rs` `a_red_gate_stops_before_ci_and_merge`, `run_issue_host.rs` `only_repo_insiders_may_waive_verify`), and `test_shim_flags.sh` now parses each row with the real binary.
  - `test_pr_fix_feedback.sh`, `test_pr_fix_gate.sh`, `test_pr_fix_graph_finish.sh` → `pr_fix_cli.rs`.
  - holder sections of `test_lock_queue.sh`, `test_lock.sh`, `test_lock_fd_leak.sh` → `run_queue_cli.rs`, `run_drain_tests.rs`.
  - `test_sprint_gate.sh` stays and now runs through the shim against `cdamux run gate-batch`.
  - Not carried over: `test_orch_trap.sh` (SIGINT/SIGTERM trap of the bash run) and `test_orch_tmux_default.sh` (`--help` text, `--sandbox` warning): `cdamux run` has no signal-handling test yet.
- [ ] Slice 12: acceptance grep, command blocks with `--dry-run`.
- [x] Slice 13: end-to-end through `cdamux` and the shims (`parity_acceptance.rs`; run on Linux, not on macOS).

## Verification

- [ ] `bash scripts/verify.sh` on every slice
- [x] ADR-033 accepted on slice 13; ADR-006 amended; ADR-002 poller superseded in part
