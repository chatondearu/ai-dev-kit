# ADR-026 — Host-wide lock for heavy verify steps

- **Status**: accepted (kept by [[ADR-031-cdamux-run|ADR-031]]: same slot files, `lock{heavy}` events added)
- **Date**: 2026-12-15
- **Tags**: #architecture #tooling

## Context

On 2026-12-14 four grok workers each ran a project's merge-gate verify. One
`nix build` took about 1046 s. The builds did not share a slot, host load
reached about 20 on 16 cores, and two workers hit grok's background-wait
while queued. The per-repo run lock ([[ADR-002-orch-auto-and-fast-lane|ADR-002]])
serializes whole runs, which would stop agents coding beside each other.
Verify levels ([[ADR-006-review-gate-fail-closed-verify|ADR-006]], #634) already
keep `verify-gate` off the worker loop. Parallel gates still collided.

## Decision

1. **Slots, not a run lock.** A heavy verify takes one slot in
   `$CDAMUX_HOME/heavy` (or the cdamux state default when `CDAMUX_HOME` is
   unset). `ORCH_HEAVY_SLOTS` defaults to 1. `0`, a leading zero, or a
   non-numeric value falls back to 1. The slot is host-wide, across repos.
2. **What is heavy.** Role `gate` (and `merge`) is heavy. Any other role is
   heavy only when the command has a line that is `heavy`, or that starts
   with `heavy ` or `heavy:`. That marker is removed before the command runs.
   Under `ORCH_VERIFY_TRUST=untrusted`, the marker is ignored only for the
   allowlist comparison. When the command under it is allowlisted, the marked
   line is kept and still takes a slot. A free-form command under the marker
   still falls through to an allowlisted legacy command.
   An unmarked slice stays parallel.
3. **The wait is visible and not part of the worker's budgets.** While queued,
   the worker's progress phase is `verify-wait`. Heartbeats report that phase,
   and it wins over a newer sibling status. The wait runs in the orchestrator
   after the agent CLI returns, so it is not part of grok's
   `--background-wait-timeout` ([[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]]).
   The silence clock ([[ADR-020-orch-run-liveness|ADR-020]]) does not count
   seconds while that worker's phase is `verify-wait`.
4. **Crash.** The slot directory is named `slot-<n>.<pid>`. The next acquire
   drops a directory whose pid is dead or a zombie. Removing that directory
   cannot delete a successor that already published a different pid.

This does not replace the per-repo run lock or the merge lock.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Hold the run lock for the whole verify | Agents could not code in parallel |
| Raise `ORCH_GROK_BG_WAIT` by the queue time | The queue is not inside the grok process; the flag cannot see it |
| Detect `nix build` / `gradle` / `lab/up` by parsing the command | The brief asks for an explicit marker, plus the gate role |

## Consequences

- **Positive**: one heavy step at a time by default, including two gates in different repos.
- **Negative**: a gate waits behind another repo's heavy step.
- **Constraint**: a slice-level Nix build, lab up, or Gradle test stays parallel until the project marks it `heavy` or moves it to `verify-gate`.

## References

- Issue [#637](https://github.com/chatondearu/ai-dev-kit/issues/637)
- [[ADR-002-orch-auto-and-fast-lane|ADR-002]], [[ADR-006-review-gate-fail-closed-verify|ADR-006]], [[ADR-020-orch-run-liveness|ADR-020]]
