# PRD-681 — orch.sh parity (review, frontier, pr-fix, watch) and shim

- **Status**: shipped
- **GitHub**: [#681](https://github.com/chatondearu/ai-dev-kit/issues/681)
- **Date**: 2026-12-19
- **Tags**: #product #cdamux #autonomy

## Problem

After epics #679 and #680, `cdamux run` implements, verifies and opens a PR, and `cdamux merge` is the only writer of the default branch. What only bash still does: the review gate, the grounding verifier and integrator, frontier gating on `Blocked by:`, spec lookup (fast-lane brief, card, plan), CI watch, pr-fix, gate-batch, the Ready poller (`orch-auto`), board reconcile, and the entry points everyone calls (`orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh`). Two engines keep drifting. Source: [[../../research/system-audit-2026-12-18|system audit]] §7 rows 13–18 and 22–25, §8 Phase C, §9 slice 9. Owner decision 7: an independent reviewer above 50 changed lines or on risk paths.

## Goals

- [ ] Review, grounding verifier and integrator are task kinds of `cdamux run`; the reviewer is tiered by diff class.
- [ ] Frontier gating, spec resolution (`cdamux task pick`), CI watch (`cdamux pr watch`), pr-fix mode, gate-batch and `--watch` exist in Rust with the bash tests translated.
- [ ] `cdamux run --repo R --issue N` ships a PR end to end (verifier, review, CI, meta merge) and `cdamux merge` refuses a PR without an approved verdict.
- [ ] Board reconcile, progress and the disk guard no longer need bash; `.orch/run` keeps logs only.
- [ ] `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh`, `orch-auto.sh`, `orch-cleanup.sh` and `headless.sh` are flag-mapping shims kept for one release; skills, prompts and rules call `cdamux`.

## Non-goals

- Deleting the scripts and rewriting `doc/` and `docs/` (epic #682).
- Changing the ADR-016 allowlist, the failure classes of ADR-024, or the tier table.
- New review policy beyond owner decision 7; an automatic rebase of stacked PRs (open decision #282).
- Workers merging: they never merge.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Orchestrator | `cdamux run --watch` starts Ready cards whose blockers are merged; reads one digest |
| Owner | A 12-line docs PR merges unattended; a 200-line Rust PR waits for an independent review verdict and the maintainer |
| Worker | pr-fix on a red review comment pushes one fix and posts its summary, never merges |
| Maintainer | Old commands in muscle memory still work through the shims for one release |

## Requirements

### Functional

- [ ] Decisions of [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] hold as written.
- [ ] Contract kept through the shim release: `ORCH_*` env names, `.orch/run/<wid>.steer`, `.orch/merge.lock`, exit codes 0/4/5/6/7/75, `orch: allow-no-checks`, `tiers.tsv`.
- [ ] Verify product failures and grounding verifier failures use the class `quality` of ADR-024 (never a tier raise). A review `changes_requested` is not a class: one fix hop, then `blocked: review: changes_requested` (ADR-006). A `review.verdict` is bound to the PR head sha; a verdict for an older sha is stale.
- [ ] A shim is fail-closed when `cdamux` is missing; it never falls back to old logic.

### Non-functional

- [ ] Every row ships with its bash test translated first (stub agent, `gh` stub, hard timeout on tests that run a stub agent, canonical paths for macOS).
- [ ] Events through the single append path, fail-open (ADR-027).
- [ ] No daemon: `--watch` is a tick called by a timer or the orchestrator.

## Related project memory

- ADRs: [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]], [[../../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]], [[../../decisions/ADR-015-global-and-nested-orchestrators|ADR-015]], [[../../decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]], [[../../decisions/ADR-024-failure-class-and-tiers|ADR-024]], [[../../decisions/ADR-029-task-graph|ADR-029]], [[../../decisions/ADR-031-cdamux-run|ADR-031]], [[../../decisions/ADR-032-cdamux-merge-locks-queue|ADR-032]]
- PRDs: [[PRD-679-cdamux-run-core|PRD-679]], [[PRD-680-cdamux-merge-locks-queue|PRD-680]], [[PRD-682-orch-removal-docs-sweep|PRD-682]]
- Research: [[../../research/system-audit-2026-12-18|system-audit-2026-12-18]]
- Open issues folded in (Rust side only, bash fixes stay separate): #664 (fast-lane shapes), #668 (verdict gate in merge), #600 (reopened issue), #381 (verify block with comments), #282 (stacked PRs, undecided)

## Open questions

1. Whether the slice 8 pipeline PR must split the verdict check of `cdamux merge`: planned default is one PR, split above about 1 500 lines.
2. `headless.sh` and `orch-cleanup.sh` have live callers (`cda-dev/conventions.md:209-210`, `aitools/prompts/bootstrap.md:82`): each gets a shim (`cdamux run --mode headless`, `cdamux run cleanup`) in slice #760; a different replacement is settled there.

## Success metrics

- The end-to-end acceptance run (slice #762) gives the same exit codes and `proj tasks` through `cdamux` and through the shims.
- `grep` for the six script names (the four entry scripts, `orch-cleanup.sh`, `headless.sh`) outside the shims returns nothing in skills, prompts, rules and `cdamux/`.

## Implementation pointer

[[../plans/PLAN-681-orch-parity-shim|PLAN-681]] — slices #750–#762.
