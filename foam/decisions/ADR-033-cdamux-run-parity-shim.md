# ADR-033 — `cdamux run` parity: review, frontier, watch, and the bash shims

- **Status**: accepted (2026-12-22, #762)
- **Date**: 2026-12-19
- **Tags**: #architecture #cdamux #autonomy
- **Amends**: [[ADR-006-review-gate-fail-closed-verify|ADR-006]] (the review gate becomes a task kind, tiered by diff class; fail-closed rules kept).
- **Builds on**: [[ADR-015-global-and-nested-orchestrators|ADR-015]] decision 1 (scope): `--watch` runs under the global orchestrator. ADR-015 is not amended.
- **Supersedes in part**: [[ADR-002-orch-auto-and-fast-lane|ADR-002]]: the `orch-auto` poller and its systemd template. The fast lane and the run lock (amended by [[ADR-032-cdamux-merge-locks-queue|ADR-032]]) are untouched.
- **Closes**: [[ADR-032-cdamux-merge-locks-queue|ADR-032]] decision 7 (review before merge).

## Context

[[ADR-031-cdamux-run|ADR-031]] and [[ADR-032-cdamux-merge-locks-queue|ADR-032]] move the worker loop, the locks, the queue and the merge to Rust and leave out rows 13–18 and 22–25 of the audit parity matrix. Until those move, `orch.sh` stays the shipping engine and two engines drift. Owner decision 7 (2026-12-18): an independent reviewer above 50 changed lines or on risk paths.

## Decision

Planned 2026-12-19 from audit §7 rows 13–18, 22–25 and Phase C:

1. **Review is a task kind.** `task.create kind=review` child of the issue task, fresh agent from `prompts/reviewer.md`, `review.verdict` event (`approved|changes_requested|skipped`) carrying the PR head `sha` it judged; a verdict whose `sha` is not the current head is stale and counts as missing. A missing verdict is an `error` verdict (blocked, no fix hop; amended by #785), not `changes_requested`. ADR-006 decision 1 otherwise stays: one fix hop, one re-review, then `blocked: review: changes_requested`. A review outcome is not an ADR-024 failure class. The review task kind carries its tier floor, `large` ([[ADR-024-failure-class-and-tiers|ADR-024]] §4, amended 2026-12-23).
2. **Tiered by diff class.** An independent reviewer runs above 50 changed lines or when the diff touches a risk path (`cdamux/crates`, `scripts/`, `.github`, skill scripts, hooks). Smaller diffs get `skipped` with the class as reason; the event keeps the digest honest. Thresholds are config, these are the defaults. The `large` floor applies only where a review runs: a small diff is not reviewed because of it.
3. **Verifier and integrator are task kinds** (`verify`, `integrate`); a grounding verifier failure is the failure class `quality` of ADR-024 (with verify product failures; review is not a class); the loop never raises the tier. Missing templates fail closed.
4. **Frontier is the scheduler.** `Blocked by:` is parsed once at `task.create` into `task.edge depends`; a task is ready only when its blockers are done; an unreachable cross-repo blocker waits. No automatic rebase of stacked PRs (open decision #282).
5. **Spec is resolved once.** `cdamux task pick` keeps the bash precedence (PLAN > trusted Agent Brief > ready card with Acceptance, also `Done when`) and writes `spec_ref` and `lane`.
6. **One ship pipeline.** `cdamux run` goes from PR opened through verifier, review, CI watch and, for a meta PR only, `cdamux merge`. `cdamux merge` refuses a PR whose last verdict is not `approved` or `skipped`, or whose verdict `sha` is not the PR head. pr-fix and gate-batch are modes of the same command; pr-fix never merges.
7. **`--watch` is a tick, not a daemon.** It lists Ready work on the frontier with a resolvable spec, starts up to the cap, drains the queue; claims carry a lease. It runs under the global orchestrator or a timer.
8. **Shims for one release.** `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh`, `orch-auto.sh` become flag-mapping shims generated from one table; `orch-cleanup.sh` and `headless.sh` get a shim over `cdamux run cleanup` and `cdamux run --mode headless` (live callers: `cda-dev/conventions.md`, `aitools/prompts/bootstrap.md`); `ORCH_*` env names, `.orch/run/<wid>.steer`, `.orch/merge.lock`, exit codes and markers are kept. A shim fails closed when `cdamux` is missing and keeps no copy of the old logic. Deletion is epic #682 and waits for the release. Dropped flags, recorded here (#906): `--sandbox` is refused with exit 2 by `cdamux run --issue` as by `--mode headless` (the shim maps it to the client's own sandbox flags in `--agent`; no bwrap wrap of verify); `--graph-plan` runs its tasks one at a time and skips the integrator agent (`ORCH_GRAPH_PLAN_PARALLEL` is ignored).
9. **Test first.** Each row ships with its bash suite translated; tests with a stub agent have a hard timeout; paths are canonical so macOS passes.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Always run an independent reviewer | Cost on every one-line docs fix; owner decision 7 chose the threshold |
| Only a cheap self-review below the threshold | No independent read; the event `skipped` plus risk paths is smaller and explicit |
| Keep `orch.sh` as the engine and `cdamux` as a wrapper | Two engines for the same decisions; the audit's point |
| Delete the scripts with the port | Callers outside this repo would break in one step |
| A long-lived `orch-auto` daemon in Rust | A tick is testable and needs no supervisor |

## Consequences

- **Positive**: one engine and one log for review, frontier, watch and merge; the shims keep old callers alive; epic #682 can delete code safely.
- **Negative**: one release with both entry paths; the review thresholds are a policy to tune.
- **Follow-up**: #750–#762 implement it; ADR accepted on #762; ADR-006 amended and ADR-002 marked superseded in part there.

## As built (accepted 2026-12-22, #762)

- Decision 6: the verdict check of `cdamux merge` applies to its default mode (ADR-016 allowlist).
  `--allow-paths any` is the maintainer's hand merge and reads no verdict (also `merge-lock.sh merge`).
  **Superseded by the amendment of 2026-12-29 below.**
- Acceptance: `cdamux/crates/cdamux-cli/tests/parity_acceptance.rs`, through `cdamux` and the shims.
  Run on Linux; the macOS run is waived for #762 and tracked on [[../board/macos-parity-run|its card]].
- Decision 8, `--sandbox`: the shims pass it through and `cdamux` refuses it with exit 2; nothing
  maps it to the client's sandbox flags.
- Decision 8, `ORCH_*` names: `ORCH_AGENT_PR_FIX` and `ORCH_FORCE_CLEAN` are read (#961).
- Decision 8, also dropped (#961): removing the worktrees of `done` issues at run end (kept unless
  `--force-clean`), board reconcile at run start and end (only `cdamux merge` runs it), and the
  integrator agent in every run.
- Decision 4: `run` and `run --watch` do not parse `Blocked by:` into edges; they gate on a live `gh`
  read. Only `task create --body` writes `depends` edges.
- Epic #681 stays open until [#959](https://github.com/chatondearu/ai-dev-kit/issues/959),
  [#960](https://github.com/chatondearu/ai-dev-kit/issues/960) and
  [#961](https://github.com/chatondearu/ai-dev-kit/issues/961) are done.

## Amendment 2026-12-29: every `cdamux merge` needs a verdict (#1038)

Only `cdamux run` wrote a verdict, and a spawned reviewer's answer was message text, so code PRs
of spawned writers merged with `--allow-paths any`, which checked nothing. Approved by the
maintainer:

1. **`cdamux run --mode review --pr N`** runs the reviewer of decision 1 on any open same-repo PR
   and records the verdict: no fix step, no run lock. The orchestrator uses it instead of
   spawning a reviewer worker. Rejected: recording a spawned reviewer's answer (two PRs of work,
   and PR code the reviewer executes could answer as the reviewer). For the same reason this
   reviewer **executes no PR code**: it reads, enforced by Claude's tool permissions (Claude only,
   no `ORCH_GUARD` or `ORCH_UNGUARDED` widens it). Verify and CI stay the merge's job. Workers may
   not run it. The verdict names the base branch as well as the head; a retargeted PR is refused.
2. **The verdict check runs in every mode.** `--allow-paths any` lifts the path limit only (also
   through `merge-lock.sh merge`).
3. **`--no-verdict "<reason>"`** is the override: refused to workers, logged as a `human` event.
4. **The merge's own clean rebase carries the verdict over** to the new head, before the CI watch.
5. **`cdamux log append` refuses `review.verdict`.**
6. **Accepted gap.** A text-guard or `--unguarded` writer, and PR code run outside the sandbox
   (verify of a run or of a rebase), can write the log file. Only a GitHub-side rule would stop it.

As built: the board reconcile merges its own PR with a `skipped` verdict it records for the head
whose diff it checked.
