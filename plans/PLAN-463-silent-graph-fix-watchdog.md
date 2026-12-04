# PLAN-463 — fix(orch): block a silent graph-fix after a time bound

- **Status**: in progress
- **PRD**: [[../prd/PRD-459-orch-run-liveness|PRD-459]]
- **GitHub**: [#463](https://github.com/chatondearu/ai-dev-kit/issues/463)
- **Date**: 2026-12-03

## Summary

`graph fix N/M` and `graph implement N/M` can sit with no pane output and no
log growth while the parent hears nothing. After `ORCH_SILENT_GRAPH_SECS`
(default 900) of that silence, send one parent `kind=report`, mark the issue
`blocked`, and do not start another fix hop.

Blocked by: #461 (same worker loop; land after the lab classifier).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] | 900 s default; silence is missing bytes; one `kind=report`; stop the next hop |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Do not reuse the "already blocked for 15 min → one reminder" timer, and do not rely on `working ⚠` alone |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Watch only `graph fix` and `graph implement` phases
- Progress is new pane output or log growth during the phase
- On expiry: one parent report (phase, issue id, bound), issue `blocked`, no next fix hop
- Constant default 900, overridable so tests use a short bound

### Out of scope

- Other phases (verify, review, CI wait)
- The ADR-011 reminder for a worker that is already `blocked`
- Killing sessions that are not this run's silent phase

## Technical approach

The worker loop starts the bound when it enters implement or fix, and clears
it when the log or the pane grows. The check runs beside the agent, not after
the agent has already returned. Expiry is a blocked return from that
iteration, using the same parent-report path #461 adds, with `kind=report`.

## Tasks

- [x] Default bound is 900 seconds under the ADR-020 name, overridable in tests
- [x] A phase whose log or pane grows before the bound stays in graph-fix
- [x] A silent phase past the bound sends one report and does not schedule the next fix hop
- [x] A second silent expiry in the same iteration does not send a second report
- [x] Verify and CI phases are not watched

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A slow agent that writes nothing for 15 minutes is blocked while still thinking | The signal matches the 2026-12-03 failure (no log at all); document the bound next to the constant |
| Tests sleep 900 seconds | Tests set the constant to a fraction of a second |

## Test plan

Seam: the worker loop's phase watchdog.

- [x] Silent fix phase, short bound → one report, status `blocked`, no next hop
- [x] Log append before the bound → phase continues
- [x] Verify phase with no output → watchdog does not fire

## Verification

- [x] `bash scripts/verify.sh`
- [x] ADR-011's existing blocked-worker reminder still has its own test
