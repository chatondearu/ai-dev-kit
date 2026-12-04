# PRD-459 — orch run liveness

- **Status**: approved
- **GitHub**: [#459](https://github.com/chatondearu/ai-dev-kit/issues/459)
- **Date**: 2026-12-03
- **Tags**: #product #orchestration #cdamux

## Problem

A ready-pickup can run for more than an hour, spend graph-fix turns on a host
lab, and never tell the parent orchestrator. On 2026-12-03, neomind #323 #324
#325 (run `20261203T160629Z`) did all three: `ci-local` failed on lab up while
`scripts/check.sh` passed, status stuck at `graph fix 2/10` with no log for
about 45 minutes, and the nested orchestrator stayed idle. Re-spawn also failed
because `.orch/run/worker-push-guard.mjs` was mode `0444`. A second `orch.sh`
for #331/#332 exited 75 and retried while that lock was still held.

## Goals

- [ ] The installed worker push guard can be replaced when it is mode `0444`, and the replacement is not left mode `0444`
- [ ] A lab, compose, or daemon verify failure blocks the issue and reports to the parent instead of entering graph-fix
- [ ] A silent `graph fix` or `implement` phase reports to the parent and blocks the issue after a named bound
- [ ] Exit 75 reports the holding run, waits until `.orch/orch.lock` is released, then retries once
- [ ] Print-mode `orch.sh` heartbeats the parent with phase, age, and issue ids

## Non-goals

- Repairing the neomind lab, podman, or compose
- Treating every `ci-local` failure as infrastructure
- Spawning workers while the repo lock is held (closed #360, [[PRD-356-orchestrator-actually-orchestrates|PRD-356]])
- Changing orch-auto's timer, merge-lock acquire / wait / release, or ADR-019 push-guard rules (#471 calls `orch_board_reconcile` only after that release; it does not change the lock)
- Redesigning inbox transport, nudge policy (#278), or the signal-hygiene map (#273)
- Implementation inside this PRD's own pull request (plans only)

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Nested orchestrator | Sees phase, age, and issue ids while `orch.sh` runs in the background |
| Ready-pickup on a repo with a lab | A lab-up failure becomes `blocked` with a parent report; product test failures still enter graph-fix |
| Second dispatch while a run holds the lock | Hears `lock held by run <id>`, then one retry after the flock drops |
| Re-spawn after a `0444` guard | Settings install replaces the file and leaves it owner-writable |

## Requirements

### Functional

- [ ] #460 — replace a mode-`0444` push guard; the installed file is owner-writable and byte-identical to the template
- [ ] #461 — classify lab up/down, compose, missing containers, and podman/docker daemon failures as `blocked` + parent `kind=report`; do not start graph-fix
- [ ] #463 — `ORCH_SILENT_GRAPH_SECS` default 900; silence during `graph fix` or `graph implement` reports once, marks the issue `blocked`, and stops the next fix hop (`Blocked by: #461`)
- [ ] #462 — on exit 75, report `lock held by run <id>`, wait for flock release, retry the same `orch.sh` once; no worker spawn
- [ ] #464 — `ORCH_HEARTBEAT_SECS` default 300; parent `kind=report` with phase, age, and issue ids when `CDAMUX_AGENT_ID` is set (`Blocked by: #463`)

### Non-functional

- [ ] Parent lines stay within the inbox limit ([[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]])
- [ ] `kind=report` for the lab and silence cases, even though the issue status is `blocked`
- [ ] Silence is missing pane/log bytes, not an unchanged phase label
- [ ] Tests use short stand-ins for the 900 s and 300 s bounds
- [ ] English artifacts; Conventional Commits
- [ ] Verify on implementation PRs: `bash scripts/verify.sh`

## Children

| Issue | Scope | Blocked by |
| ----- | ----- | ---------- |
| [#460](https://github.com/chatondearu/ai-dev-kit/issues/460) | `0444`-safe push-guard install | — |
| [#461](https://github.com/chatondearu/ai-dev-kit/issues/461) | Lab / daemon verify → `blocked` | — |
| [#462](https://github.com/chatondearu/ai-dev-kit/issues/462) | Exit 75 waits, then one retry | — |
| [#463](https://github.com/chatondearu/ai-dev-kit/issues/463) | Silent graph-fix watchdog | #461 |
| [#464](https://github.com/chatondearu/ai-dev-kit/issues/464) | Parent heartbeat | #463 |

#460, #461, and #462 are the dispatch frontier. #463 and #464 share the worker
loop and the parent-report surface with #461, so they stack instead of landing
in parallel.

## Follow-on

Not one of the five liveness children. Lock acquire, wait, and release stay as
they are.

| Issue | Scope | Blocked by |
| ----- | ----- | ---------- |
| [#471](https://github.com/chatondearu/ai-dev-kit/issues/471) | After `merge-lock.sh` merges and releases the lock, call `orch_board_reconcile` (ADR-016 §3b) | — |

## Related project memory

- ADRs: [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]], [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]], [[../foam/decisions/ADR-002-orch-auto-and-fast-lane|ADR-002]], [[../foam/decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]], [[../foam/decisions/ADR-015-global-and-nested-orchestrators|ADR-015]], [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]], [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]]
- Follow-on #471: [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] §3b
- Prior epic: [[PRD-356-orchestrator-actually-orchestrates|PRD-356]] (no worker-spawn fallback on exit 75)
- Open, not duplicates: [#273](https://github.com/chatondearu/ai-dev-kit/issues/273), [#277](https://github.com/chatondearu/ai-dev-kit/issues/277), [#278](https://github.com/chatondearu/ai-dev-kit/issues/278)

## Open questions

None. Bounds are the ADR-020 defaults (900 s silence, 300 s heartbeat).

## Success metrics

- A lab-up verify failure produces no `graph fix 2/10`
- A parent inbox shows either a heartbeat or a silence/lab/lock report within one bound, without a human poke
- Re-installing settings onto a `0444` guard succeeds

## Implementation pointer

Plans: `plans/PLAN-460-guard-mode-0444.md`, `plans/PLAN-461-lab-verify-blocked.md`, `plans/PLAN-462-lock-retry-after-release.md`, `plans/PLAN-463-silent-graph-fix-watchdog.md`, `plans/PLAN-464-orch-parent-heartbeat.md`, `plans/PLAN-471-merge-lock-board-reconcile.md`.
