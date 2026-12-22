# ADR-020 — orch run liveness: visible runs, no host-lab fix loop

- **Status**: superseded in part by ADR-031
- **Date**: 2026-12-03
- **Tags**: #architecture #tooling #autonomy #cdamux
- **Amends**: [[ADR-011-cdamux-unified-state-model|ADR-011]] §3 (hang display) and §5 (parent messages)
- **Superseded in part by**: [[ADR-031-cdamux-run|ADR-031]] (accepted 2026-12-20) and [[ADR-032-cdamux-merge-locks-queue|ADR-032]]. Per decision:

| Decision | Owner now | Note |
| -------- | --------- | ---- |
| 1 push guard replaceable | ADR-020 (untouched; already superseded by ADR-019 amendment 2026-12-10) | |
| 2 host lab is not a product bug | ADR-020 (untouched) | `cdamux run` applies it as `verify.end.class=hostlab`, rc 5 (ADR-031 §4); the `orch.sh` rule stays until epic #681 |
| 3 silent graph phase | ADR-031 §6, watchdog (#727) | replaced, with the 2026-12-15 (heavy wait) and 2026-12-19 (worktree edit) amendments; one table of thresholds, `[run.watchdog]` / `ORCH_SILENT_GRAPH_SECS` |
| 4 exit 75 waits, then one retry | ADR-032 (#730) | **superseded in part by ADR-032** (accepted 2026-12-21), with the 2026-12-11 queue amendment; the wait + one retry stays as the enqueue-failure fallback |
| 5 heartbeat | ADR-031 §9, ported in #724 | unchanged behaviour: `ORCH_HEARTBEAT_SECS`, default 300 |
| 2026-12-07 amendment, `kind=error` blocked notices | ADR-031 §9, ported in #724 | unchanged: `blocked` and `error` end notices stay `kind=error` |

`orch.sh` keeps running decisions 3 and 4 as written until epic #681 retires it; they bind `orch.sh`, not `cdamux run`.

## Context

Owner GO 2026-12-03, from neomind ready-pickup #323 #324 #325. `orch.sh` run
`20261203T160629Z` ran about 1 h 45 min. `scripts/check.sh` passed. `ci-local`
failed on lab up (podman compose). The run sat at `graph fix 2/10` with no log
for about 45 min. The nested orchestrator was idle because print-mode `orch.sh`
sends a parent message only when a worker finishes and once at run end
([[ADR-011-cdamux-unified-state-model|ADR-011]] §5).

The same run left `.orch/run/worker-push-guard.mjs` mode `0444`, so every later
settings copy printed `Permission denied`. A second `orch.sh` for #331/#332
exited 75 and was retried at once while `.orch/orch.lock` was still held.

[[ADR-011-cdamux-unified-state-model|ADR-011]] §3 shows `working ⚠` when a pane
is quiet and does not change the stored status. Its 2026-11-23 amendment also
sends one reminder when a worker is **already** `blocked` for 15 minutes. Neither
rule stops a silent graph-fix, nor marks the issue `blocked`.

Closed #360 and shipped [[../prd/PRD-356-orchestrator-actually-orchestrates|PRD-356]]
rejected an exit-75 fallback that spawns workers while the lock is held. That
rejection stands.

## Decision

1. **Installed push guard is replaceable.** The orch settings install replaces
   `.orch/run/worker-push-guard.mjs` even when the existing file is mode `0444`.
   The file that install leaves in place is owner-writable (not `0444`). The
   template bytes stay the ADR-019 pair. The cdamux copy under
   `$CDAMUX_HOME/settings/` is a different path and is unchanged here.
   *Superseded 2026-12-10 (PRD-533, #534):* the guard is the `cda-hook` binary named by
   absolute path; nothing is copied into `.orch/run/` any more (ADR-019 amendment
   2026-12-10).
2. **Host lab is not a product bug.** When verify fails and the failing step is
   lab up/down, compose, missing containers, or the podman/docker daemon, the
   issue becomes `blocked` and the parent receives `kind=report`. Graph-fix does
   not start. A product failure in the same command still uses the fix budget.
   An unrecognised failure keeps today's loop.
3. **Silent graph phase.** While the phase is `graph fix N/M` or
   `graph implement N/M`, no new pane output, no log growth and no worktree
   file edit (amendment 2026-12-19) for
   `ORCH_SILENT_GRAPH_SECS` (default **900**) sends one parent `kind=report`,
   marks the issue `blocked`, and does not start another fix hop. A growing log
   does not trip it. This is not the ADR-011 reminder for an already-blocked
   worker.
4. **Exit 75 waits, then one retry.** The launcher reports `lock held by run <id>`
   to the parent, waits until the flock on `.orch/orch.lock` is released (poll
   or inotify), then runs the same `orch.sh` once. A second 75 reports and
   stops. The wait is in that background launcher, not a foreground sleep in
   the orchestrator turn. No worker is spawned as a fallback. orch-auto's timer
   is unchanged. The merge lock is unchanged.
5. **Heartbeat.** Print-mode `orch.sh` with `CDAMUX_AGENT_ID` set sends a short
   parent `kind=report` every `ORCH_HEARTBEAT_SECS` (default **300**): phase,
   age, issue ids. It does not replace the per-worker terminal message or the
   run-end message. No parent means no heartbeat.

Parent text for decisions 2 and 3 is `kind=report` even though the issue is
`blocked`. Do not rely on the mapping that turns a `blocked` progress phase
into `kind=error`. *Superseded by the amendment 2026-12-07 below: they are
`kind=error`.*

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep ADR-011 §3 (`working ⚠`, status unchanged) for a silent graph-fix | The 2026-12-03 run stayed silent for ~45 min with a live `orch.sh` and an idle parent |
| Treat every `ci-local` failure as infrastructure | A product test in that command must still enter graph-fix |
| Retry exit 75 immediately | The #331/#332 retry ran while the lock was still held |
| On exit 75, spawn workers anyway | Rejected by #360 and PRD-356; two workers on one issue race |
| Heartbeat on every progress tick | Floods the parent inbox (open #273) |
| One issue that only updates the skill prompt | The 2026-11-23 audit showed prompt-only rules do not hold; the wait, the classifier, and the watchdog are code |

## Consequences

- **Positive**: a nested orchestrator sees a long run; a host lab stops burning the fix budget; a `0444` guard does not break the next spawn.
- **Negative**: two new timers (`900` s silence, `300` s heartbeat) can mark a slow-but-live agent `blocked` if its pane and logs stay empty. The silence signal is bytes, not the phase label. Exception (2026-12-15): phase `verify-wait` freezes that clock ([[ADR-026-heavy-verify-lock|ADR-026]]).
- **Constraint**: exit 75 still means one run at a time ([[ADR-002-orch-auto-and-fast-lane|ADR-002]]). The retry starts only after release.
- **Constraint**: messages stay within the inbox limit ([[ADR-018-message-delivery-wake-line|ADR-018]]).

## Amendment 2026-12-07 — blocked notices are `kind=error`

Owner decision 2026-12-07 (board card `orch-token-leftover`, after #485). Since the
[[ADR-018-message-delivery-wake-line|ADR-018]] amendment of the same day a `report`
never wakes on its own (ceiling 30 min). The three `graph.sh` blocked notices
(decision 2 host lab, decision 3 silent graph, and a silent graph-plan task) need
the orchestrator now: the issue is `blocked` and nothing will move until someone
acts. They are now sent as `kind=error`, through the shared
`orch_cdamux_parent_report` helper (`lib/cdamux_state.sh`). It keeps the
per-issue marker, so a following progress `blocked` sends no second line.

Unchanged: heartbeats (decision 5), the exit 75 lock notices (decision 4) and the
run-end message stay `kind=report`.

## Amendment 2026-12-11 — exit 75 enqueues for the holding run

*Superseded in part by [[ADR-032-cdamux-merge-locks-queue|ADR-032]]: the queue and drain are `cdamux run --queue` / `cdamux run drain`.*

Owner GO 2026-12-11 ([#549](https://github.com/chatondearu/ai-dev-kit/issues/549),
[[../archive/prd/PRD-549-orch-lock-queue|PRD-549]]). On 2026-12-10/11 three pr-fix
runs (#540, #541, #542) waited hours behind another session's ready-pickup on
the same lock; one gave up on a second 75 and its job was lost. Decision 4
changes:

- On exit 75 the launcher writes the job (mode, issues or PR, requester agent,
  an `ORCH_*` env allowlist) to `.orch/queue/` atomically, prints
  `queued for run <id>`, and exits 0.
- The lock holder drains the queue into its pool (at start, between slots,
  before release), within `ORCH_MAX_PARALLEL`. One issue or PR never gets two
  workers: dedupe across the run, the queue and claimed jobs.
- **1a**: a queued job's `done` / `blocked` / `error` go to its requester, not
  to the holder's parent.
- **2a**: the queue is durable. Undrained jobs survive the run; the next lock
  holder drains them first and requeues claims of dead runs, except a claim
  whose worker is still alive. The run re-checks the queue after release and the
  launcher re-checks the lock after enqueue; either side that sees work and a
  free lock starts a drain run. A held lock does not prove a live run (children
  of a killed run inherit it), so the drain waiter retries for a bounded time,
  then sends the requester `kind=error`; the job stays queued. The bound counts
  only while no holding run, and no worker on the job, is alive.
- The wait + one retry stays only as the fallback when enqueue fails.

Unchanged: one run per repo ([[ADR-002-orch-auto-and-fast-lane|ADR-002]]), no
worker spawn while the lock is held, orch-auto and the merge lock.

## Amendment 2026-12-19 — a worktree edit is not silence

`claude -p` prints only when it exits, so a working agent adds no log or pane
bytes (#673, #675, #676 blocked at 900 s while editing). When the bound expires,
a file changed in the worktree since the last reset (excluding `.git`,
`node_modules`, `target`, `dist`, `.nuxt`, `.venv`) restarts the clock. A hung
agent edits nothing and still blocks.

## Amendment 2026-12-15 — heavy-lock wait is not silence

Owner GO 2026-12-15 ([#637](https://github.com/chatondearu/ai-dev-kit/issues/637),
[[ADR-026-heavy-verify-lock|ADR-026]]). Decision 3 still keys off log and pane
bytes. One exception: while that worker's progress phase is `verify-wait`
(queued on the host heavy lock), those seconds do not count. The clock starts
again when the phase changes. Heartbeats name `phase=verify-wait` even when a
sibling worker wrote a newer status.

## References

- Epic [#459](https://github.com/chatondearu/ai-dev-kit/issues/459), [[../archive/prd/PRD-459-orch-run-liveness|PRD-459]]
- Children [#460](https://github.com/chatondearu/ai-dev-kit/issues/460) [#461](https://github.com/chatondearu/ai-dev-kit/issues/461) [#462](https://github.com/chatondearu/ai-dev-kit/issues/462) [#463](https://github.com/chatondearu/ai-dev-kit/issues/463) [#464](https://github.com/chatondearu/ai-dev-kit/issues/464)
- [[ADR-019-worker-permission-boundary|ADR-019]], [[ADR-015-global-and-nested-orchestrators|ADR-015]]
