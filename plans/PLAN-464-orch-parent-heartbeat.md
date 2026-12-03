# PLAN-464 — feat(orch): heartbeat print-mode runs to the parent orchestrator

- **Status**: draft
- **PRD**: [[../prd/PRD-459-orch-run-liveness|PRD-459]]
- **GitHub**: [#464](https://github.com/chatondearu/ai-dev-kit/issues/464)
- **Date**: 2026-12-03

## Summary

A nested orchestrator does not see a print-mode `orch.sh` that is still
running, because parent messages fire when a worker reaches a terminal phase
and once at run end. Send a short `kind=report` on a fixed interval: phase,
age, issue ids.

Blocked by: #463 (same parent-report surface; land after the watchdog).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] | Default 300 s; phase + age + issue ids; only when a parent id is set |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Keep the per-worker terminal message and the run-end message |
| [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]] | One short line, inside the inbox limit |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Interval constant default 300 seconds, overridable in tests
- Report text: current phase, run age, issue ids of this invocation
- No `CDAMUX_AGENT_ID` → no heartbeat
- Operator doc one-liner for the interval

### Out of scope

- A message on every progress update
- Nudge debounce (#278) and inbox filtering (#273)
- Heartbeats from workers; this is the `orch.sh` process

## Technical approach

The print-mode run loop (the process the orchestrator backgrounds) arms one
timer. Each tick reads the current phase and the issue list already on the
command and sends one parent report. Terminal and run-end messages stay as
they are. The first tick waits one interval so a short run does not add a
line before it finishes. Name the interval and the three fields in
`doc/orchestration.md`.

## Tasks

- [ ] Default interval is 300 seconds under the ADR-020 name
- [ ] Each tick's text contains the phase, the age, and the issue ids, and stays short
- [ ] Ticks are at least one interval apart
- [ ] With no parent id, the tick sends nothing
- [ ] A run that ends before the first interval sends the usual run-end message and no heartbeat
- [ ] Operator doc names the interval and the three fields

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Inbox flood on a long run | 300 s default is about 20 lines over two hours, not one per progress write |
| Heartbeat and the silence report disagree | Heartbeat reads the same phase the watchdog updates, including `blocked` |

## Test plan

Seam: the run loop's timer, with a fake parent sender.

- [ ] Parent set, short interval, phase advances → reports show the new phase, age, and issue ids, spaced by the interval
- [ ] Parent unset → zero sends
- [ ] Run ends inside the first interval → run-end message only

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] Existing parent-message tests still expect one terminal message and one run-end message, plus heartbeats only when the interval elapses
