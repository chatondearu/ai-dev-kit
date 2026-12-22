# PLAN-679 — `cdamux run` core: port the orch.sh worker loop

- **Status**: shipped
- **PRD**: [[../prd/PRD-679-cdamux-run-core|PRD-679]]
- **GitHub**: [#679](https://github.com/chatondearu/ai-dev-kit/issues/679) — slices #720–#728
- **Date**: 2026-12-19

## Summary

`cdamux run --repo R --issue N` in Rust: a verify runner, heavy slots, tier and client resolution, launch through adapters, the implement → verify → fix loop, failure class, steer as an event and one watchdog. Design: audit §7 rows 5–12, roadmap slice 7.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-031-cdamux-run|ADR-031]] | Accepted in slice #728 (2026-12-20); supersedes ADR-020 in part (decision 3, silence amendments; heartbeat ported in #724, queue to ADR-032) and the ADR-024 §6 channel |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | Every fact is appended through `cdamux log append`, fail-open; needs #673 |
| [[../../decisions/ADR-029-task-graph|ADR-029]] | A run is a task (`task.create`, `task.update`, `task.steer`); needs #677 |
| [[../../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Launch wraps the cdamux sandbox; push and PR only through the worker helpers |
| [[../../decisions/ADR-030-agent-adapters|ADR-030]] | No `match` on a client name; launch and tier flags come from the adapter |
| [[../../decisions/ADR-024-failure-class-and-tiers|ADR-024]] | §2 classes and §3 tier table kept; the loop never raises the tier; §6 steer channel superseded, one-steer-then-stop limit kept. Grounding-verifier class is epic #681 |
| [[../../decisions/ADR-026-heavy-verify-lock|ADR-026]] | Kept: same slot files, events added |
| [[../../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] | Verify fails closed when no command resolves |
| [[../../decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrapping in code or tests |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `cdamux verify`, heavy slots, `cdamux tier resolve`, client precedence and launch, `cdamux run --repo R --issue N` through "open the PR", failure class, steer, watchdog.
- Translation of the bash tests of each row into Rust tests, with a stub agent.
- ADR-031 accepted, `cdamux/docs/run.md`, events docs.

### Out of scope

- Rows 13–18 and 22–25 of audit §7 (review, verifier agent, integrator, frontier, fast lane, PR watch, pr-fix, gate-batch, `--watch`, reconcile): epic #681.
- Run lock, queue, merge: epic #680.
- Editing `orch.sh` or `lib/*.sh`; shims and deletion: epics #681, #682.

## Technical approach

New modules in `cdamux-core`: `verify.rs` (resolution, levels, classes), `heavy.rs` (slot files + `lock` events), `tiers.rs` extended (role precedence), `launch.rs` (client per role, preflight, settings, runner over the adapter), `run/` (`mod.rs` state machine, `steer.rs`, `watchdog.rs`). `cdamux-cli` gets `verify`, `tier resolve` and `run`. The loop is a state machine driven by `verify.end.class` and `agent.exit.class` (audit §7 row 5): each transition appends an event first, then acts; the run JSON is a projection cache (#677). Contract kept so docs change once: `ORCH_*` env names, `.orch/run/<wid>.steer`, `tiers.tsv`, `$CDAMUX_HOME/heavy/`, exit codes 0/4/5/6/7.

Slice sizing follows the epic note: each row ships with its bash tests translated; a PR near 1 500 lines is split by row. Slices #723 (launch) and #724 (loop) are the largest.

## Slices

One PR each. Numbers are GitHub issues; "Blocked by" lists only hard dependencies. #673 (log, PR #694), #719 (proj fold), #677 (task graph), #695 and #697 (adapters) are in flight: slices are designed against [[PLAN-673-event-log-v2|PLAN-673]], [[PLAN-677-task-graph-projections|PLAN-677]] and [[PLAN-678-agent-adapter-acp|PLAN-678]].

| Slice | Issue | Blocked by | Rows | Tasks |
| ----- | ----- | ---------- | ---- | ----- |
| 1 | #720 | #673 | 6, 7 | `cdamux verify`: 5-step resolution, levels, untrusted allowlist, class per step, `verify.*` events |
| 2 | #721 | none | 11 | Tier resolution `--tier` > `--tier-<role>` > default; `cdamux tier resolve` |
| 3 | #722 | #720 | 8 | Heavy slots as `lock` events, same slot files, shared with bash |
| 4 | #723 | #721, #697 | 12 | Client per role, trust preflight, settings, tmux runner through the adapter |
| 5 | #724 | #720, #723, #677 | 5 | `cdamux run --repo R --issue N`: loop, worktree, context, open PR, `run.*` events, heartbeat. Two PRs on the issue: (a) worktree + context, (b) loop + open PR |
| 6 | #725 | #724 | 7 | Failure class drives the loop (agent `infra`/`quality`, verify `product`/`hostlab`); `agent.exit.class`. Grounding verifier excluded (epic #681) |
| 7 | #726 | #724 | 9 | `task.steer` consumed by the loop, second steer stops rc 4; `.steer` file shim |
| 8 | #727 | #722, #725 | 10 | One watchdog over `tool.call`, pane bytes, worktree edits; heavy wait pauses the clock (needs #722 slot events) |
| 9 | #728 | #722, #726, #727 | — | End-to-end acceptance; ADR-031 accepted; docs |

Order when unblocked: 2 ∥ 1, then 3 ∥ 4, then 5, then 6 ∥ 7, then 8, then 9. Only slice 2 (#721) can start now; slice 1 (#720) waits for #673; slice 4 (#723) waits for #697 (itself behind #688). #721 and #695 both touch `tiers.rs`: the later PR rebases onto the earlier one and re-runs the golden tests.

## Tasks

- [x] Slice 1 (#720)
- [x] Slice 2 (#721)
- [x] Slice 3 (#722)
- [x] Slice 4 (#723)
- [x] Slice 5 (#724)
- [x] Slice 6 (#725)
- [x] Slice 7 (#726)
- [x] Slice 8 (#727)
- [x] Slice 9 (#728)
- [x] Follow-up #880: steer and watchdog wired into `cdamux run`, stale merged PR ignored on rerun

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The loop is the core (risk H): behaviour drifts from bash | Translate `test_loop.sh`, `test_graph.sh`, `test_agents.sh` case by case; list the cases in each PR |
| Verify precedence must stay byte-compatible | Step-by-step precedence test; `lib/verify.sh` untouched so both can be run on one repo and compared |
| Two engines share slot files and run state during the transition | Same file names and formats; cross-engine tests (bash holds, Rust waits, and the reverse) |
| #723 and #724 pass 1 500 lines | #724 is pre-split (worktree + context, then loop + open PR); #723 splits preflight/settings vs runner if it passes the limit, asked to the maintainer |
| Slice 4 waits behind #697 → #688 → #686 merged (Linux live check is in the final QA, PLAN-674) | Slices 1–3 do not depend on it; schedule #686 early |
| Watchdog thresholds wrong for print-mode clients (#522, #669) | Three activity signals, any counts; tests for each signal alone |
| Steer written during verify hits a relaunch | Window rule ported from `lib/graph.sh`, tested |

## Test plan

- [x] Slice 1: precedence table test; fail-closed; untrusted allowlist; class table from `test_verify_infra.sh`.
- [x] Slice 2: tier cases of `test_agents.sh`; CLI output equals the bash functions on every tier row.
- [x] Slice 3: `test_heavy_lock.sh` cases; bash holder vs Rust waiter and the reverse.
- [x] Slice 4: `test_agents.sh` launch cases; throwaway tmux server for the runner.
- [x] Slices 5–8: `test_loop.sh`, `test_graph.sh`, `test_pr_merged_midrun.sh`, `test_silent_graph.sh` cases with a stub agent.
- [x] Slice 9: end-to-end on a fixture repo (`cdamux-cli/tests/run_cli.rs`): success, failing verify, host-lab, steer, second steer, silent, crash; the fold of the log equals the run caches.

## Verification

- [x] `bash scripts/verify.sh` on every slice
- [x] ADR-031 accepted on slice 9; ADR-020 marked superseded in part (per-decision table), ADR-024 §6 channel marked superseded
