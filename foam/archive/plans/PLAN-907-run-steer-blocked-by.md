# PLAN-907 — wire `.steer` reading and `Blocked by:` gating into `cdamux run`

- **Status**: draft
- **PRD**: [[../../prd/PRD-681-orch-parity-shim|PRD-681]]
- **GitHub**: [#907](https://github.com/chatondearu/ai-dev-kit/issues/907) (blocks #760)
- **Date**: 2026-12-21

## Summary

Both behaviours are ported but not called by a direct run.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | `.orch/run/<wid>.steer` kept; unreachable blocker waits |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | Steers go through the single append path |

## Technical approach

Call `run_steer::shim_scan` from the interrupt poll of `run_issue.rs`. Gate `run --issue` in `cmd_run` with the check already used for queued jobs (`queue.rs`); queued jobs are not gated twice.

## Tasks

- [x] `.steer` scan in the run loop
- [x] Blocker gate on direct runs (`ORCH_FRONTIER=0` disables)

## Test plan

- [ ] File steer relaunches once, second stops with rc 4; open blocker exits 1 and starts nothing.

## Verification

- [ ] `bash scripts/verify.sh`
