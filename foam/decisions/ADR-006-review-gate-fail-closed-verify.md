# ADR-006 — Independent review gate and fail-closed verify

- **Status**: accepted (amended by [[ADR-033-cdamux-run-parity-shim|ADR-033]])
- **Date**: 2026-11-01
- **Tags**: #architecture #tooling #quality #autonomy

## Context

The 2026-11-01 kiss-audit ([[../prd/PRD-90-kiss-audit-2026-11|PRD-90]],
findings 1 and 2) showed the two defects that defeat the kit's purpose ("the
agent delivers, I verify and decide"):

1. **Nobody independent reads the diff.** `prompts/reviewer.md` was never
   rendered by any script; the worker "reviewed" its own work inside the same
   context, and the grounding verifier was off by default (`ORCH_GRAPH_VERIFY=0`).
2. **Verify was trivially green.** `orch_resolve_verify` fell back to `true`
   when nothing matched, a trailing `verify:` line in `AGENTS.md` shadowed the
   real "Verify" block, and a failed verify re-sent the same prompt blind.

[[ADR-002-orch-auto-and-fast-lane|ADR-002]] (AFK pickup) makes this worse: a
lazy worker is caught by nobody before the operator opens the PR.

## Decision

1. **Independent review gate** in `orch_ready_pickup_one` (after the worker
   loop and once the PR exists): render `prompts/reviewer.md` into a fresh
   prompt and run it in a fresh agent call. The reviewer ends with
   `REVIEW: approved` or `REVIEW: changes_requested` (no verdict = review error,
   amended 2026-12-20). `changes_requested` → exactly **one** worker fix iteration whose
   prompt carries the findings → one re-review → still `changes_requested` →
   status `blocked`, reason `review: changes_requested`. No new mode, no knob.
2. **`ORCH_GRAPH_VERIFY` defaults to `1`**: the grounding verifier is part of
   the gate; `0` disables it explicitly.
3. **Verify resolution prefers the fenced block** under a `Verify` heading or
   bold line in `AGENTS.md` over a `verify:` line; the block runs under `set -e`.
4. **Fail closed**: no verify command found by any heuristic → `blocked` with
   reason `verify: no command (add 'orch: allow-no-verify' to the issue body to
   skip)`. The silent `true` fallback is gone.
5. **Retry prompts carry evidence**: when verify fails, the next iteration's
   prompt appends `## Previous verify output (failed)` with the last 40 lines.
6. **Verifier rules**: `prompts/verifier.md` fails when the diff adds
   `TODO|FIXME|\.skip\(|xit\(` or deletes test files the plan's Test plan does
   not name, quoting the offending hunk.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep the worker's self-review (worker.md step 5) as the only review | Same context that wrote the code; finding 1 stays |
| Fail-open verifier/reviewer when the agent prints no verdict | Rubber-stamp by silence; the gate must fail closed |
| Unlimited review ↔ fix rounds | Burns agent calls AFK; two verdicts are enough to hand a human a clear diff |
| Keep `true` fallback with a warning | The warning was already there and ignored; `done` on an unverified diff is the defect |
| A new `ORCH_REVIEW=0` knob | PRD-90 forbids new config surface beyond `orch: allow-no-verify` |
| Per-node review in `--graph-plan` tasks | Tasks share one worktree and no PR; the handoff to `orch_ready_pickup_one` already applies the gate once on the full diff |

## Consequences

- **Positive**: a Ready issue reaches `done` only after an independent reviewer
  approved the diff and a real verify ran; retries see why they failed.
- **Negative**: two extra agent calls per issue (reviewer, verifier), up to four
  when the first review requests changes; repos without any test command now
  block instead of passing.
- **Escape hatch**: the literal `orch: allow-no-verify` in the issue body keeps
  the old `true` behavior for that issue only (harness sets
  `ORCH_ALLOW_NO_VERIFY=1`); `ORCH_VERIFY=<cmd>` still overrides resolution.
  `headless.sh` on a repo without a verify command now exits non-zero unless
  `ORCH_VERIFY` is set.
- **Constraint**: reviewer and verifier never edit, commit, push, or merge.
  Harness tests stubbing an agent must answer `REVIEW: approved` and create
  `.orch/verifier-ok` to reach `done`.

## Amendments

- **2026-12-31** (factory slice 1.13), decision 1: a blocking finding carries a failure scenario or a
  fix, and the writer reviews its own diff once. A review round is a new head after changes were
  asked. From round 2 only data loss, a security hole or an unmet acceptance criterion blocks
  (the third by maintainer decision on PR #1132): every other point is listed under
  `#### Cards`, the verdict is `approved`, and the parent creates the cards. From round 2 the
  reviewer may write `simplify`: blocked at once, no fix hop, and `cdamux merge` refuses it and
  sends it to the maintainer instead of proposing another review. **Accepted
  consequence**: a second-round approval can leave an Important point on a card, never an unmet
  acceptance criterion. The harness reads only the verdict word, so this rule is the reviewer's to
  apply. Verifier and reviewer both stay.
- **2026-12-22** (#762, [[ADR-033-cdamux-run-parity-shim|ADR-033]] decisions 1-2), decision 1: the
  review gate is a task kind of `cdamux run` (`task.create kind=review`, `review.verdict` with the
  judged head sha), not a step of `orch_ready_pickup_one`, and it is tiered by diff class. The
  independent reviewer runs above 50 changed lines or on a risk path; a smaller diff gets `skipped`
  with the class as reason. The fail-closed rules are kept: one fix hop, one re-review, and no verdict
  or a stale sha is `error` (blocked, no fix hop, amendment 2026-12-20). `cdamux merge` in its default
  mode refuses a PR without an `approved` or `skipped` verdict on its head.
- **2026-12-14** ([#634](https://github.com/chatondearu/ai-dev-kit/issues/634)):
  `orch_resolve_verify` takes a role. `worker` and `pr-fix` use `verify-slice`,
  `pr` uses `verify-pr`, `gate` uses `verify-gate` (an `AGENTS.md` line, else
  `.cda/verify.toml`). A declared level beats the fenced Verify block for that
  role only. A missing level still follows decision 3 and does not borrow
  another level, so a worker never runs `verify-gate`. `ORCH_VERIFY` still
  overrides.   The worker loop runs `verify-pr` after a green slice when that
  level is declared. After review approves, ready-pickup runs `verify-gate`
  once when it is declared (an up-to-date branch and a skipped ADR-016 merge
  included); the worker log does not contain it. The merge re-verify passes
  role `gate` again after a behind-rebase. Under `ORCH_VERIFY_TRUST=untrusted`,
  a level the allowlist rejects falls through to an allowlisted legacy command.
- **2026-11-03** ([#130](https://github.com/chatondearu/ai-dev-kit/issues/130)):
  `.orch/verifier-ok` / `.orch/verifier-fail` are cleared before every verifier
  pass, so a marker left by an earlier pass (review fix, reused worktree) never
  decides the current one. `orch_loop_worker` delegates to `orch_graph_worker`:
  the verifier runs in both loop modes (`--no-graph` only stops `current.json`
  writes). In the fast lane the verifier reads `.orch/brief.md` as its contract.

## References

- `skills/core/cda-dev/scripts/orch.sh` (`orch_ready_pickup_one`),
  `lib/verify.sh`, `lib/loop.sh`, `lib/graph.sh`
- `skills/core/cda-dev/prompts/reviewer.md`, `prompts/verifier.md`
- `skills/core/cda-dev/conventions.md` § Ready-pickup flow, § Verify resolution
- Tests: `skills/core/cda-dev/scripts/tests/test_verify_gate.sh`, `test_loop.sh`
- Issues: [#92](https://github.com/chatondearu/ai-dev-kit/issues/92),
  epic [#90](https://github.com/chatondearu/ai-dev-kit/issues/90)
- [[ADR-002-orch-auto-and-fast-lane|ADR-002]],
  [[ADR-005-cda-graph-orchestration|ADR-005]]
- **2026-11-03** ([#140](https://github.com/chatondearu/ai-dev-kit/issues/140)):
  a missing `prompts/verifier.md` fails the grounding pass instead of passing;
  `headless.sh` sets `ORCH_PROMPTS_DIR` so the verifier also runs headless; the
  tail of `.orch/verifier-fail` is appended to the next iteration's prompt.
  `pr-fix` checks the PR (fork, head = default branch, unreadable metadata →
  `blocked`) before any worktree or checkout of its code.
- **2026-11-13** (amended 2026-11-28): a Critical or Important finding
  carries a proof (a loop that goes red, as in `cda-diagnose` Phase 1, or a
  trace through every caller) and survives a refute pass. “Fresh sub-agent”
  means the orch.sh reviewer process or a cdamux review worker, not Cursor
  Task / host IDE sub-agents. Writer self-review is still not the gate.
  Unproven findings are dropped. Levels, the verdict line, the one-fix loop,
  fail-closed verify, the sentinel verdict file, and reviewer tier `large`
  for orch.sh are unchanged (reviewer tier: a floor of `large`,
  [[ADR-024-failure-class-and-tiers|ADR-024]] §4).
- **2026-11-23** (orchestration audit M12/M14): the verdict is read only from
  a sentinel file (`approved` | `changes_requested`) in a `mktemp -d` dir
  outside the worktree and `.orch/`, next to the rendered reviewer prompt; the
  dir path reaches the harness through the environment (never argv), is hidden
  from the agent's own environment and removed after the review. stdout no
  longer counts, and code under review cannot write a verdict at a known path. The reviewer runs at tier `large` at least and
  never inherits the worker's `ORCH_TIER`
  ([[ADR-024-failure-class-and-tiers|ADR-024]] §4). `pr-fix` runs the same
  gate (one fix iteration, one re-review). Harness test stubs write
  the `Verdict file:` path from the prompt instead of printing `REVIEW: approved`.
- **2026-12-20** (#785), decision 1: no verdict is a review error, not
  `changes_requested`. The verdict file may hold `error` (a verify or test command
  was denied or cannot run); `error`, a missing or unreadable verdict file and a
  non-zero reviewer exit make `orch_review_run` return 3. The gate then runs **no**
  fix iteration and blocks with `review: error — reviewer wrote no verdict (see
  <log>)`. Still fail closed: never approved, never mergeable. The one-fix loop
  stays for `changes_requested`.
