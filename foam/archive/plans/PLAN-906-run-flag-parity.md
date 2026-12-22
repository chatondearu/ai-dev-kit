# PLAN-906 — `cdamux run` flag parity with `orch.sh`

- **Status**: in-review
- **PRD**: [[../../prd/PRD-681-orch-parity-shim|PRD-681]]
- **GitHub**: [#906](https://github.com/chatondearu/ai-dev-kit/issues/906) (blocks #760)
- **Date**: 2026-12-21

## Summary

Repeated `--issue`, `--graph-plan`, `--sandbox`, `--fail-fast`, `--force-clean`.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | Flags keep bash behaviour and exit codes; a dropped one is recorded there |
| [[../../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Never weaken the worker boundary |
| [[../../decisions/ADR-029-task-graph|ADR-029]] | Graph plan goes through `task plan` edges |

## Technical approach

Multi-issue reuses the pool of `run_drain.rs` (own ids vs queued jobs) and the integrator of `grounding.rs`. Graph plan: `task plan`, then run ready tasks by frontier, then the issue run. Sandbox: verify is not wrapped today; decide wrap vs documented drop first.

## Tasks

- [x] Decide `--sandbox`: refused with exit 2, recorded in ADR-033
- [x] Repeated `--issue`, `--fail-fast`, summary
- [x] `--graph-plan` (sequential, no integrator agent; recorded in ADR-033)
- [x] `--force-clean`

One PR per task group if the diff grows large.

## Test plan

- [x] `run_flags_cli.rs` (multi-issue, fail-fast, graph-plan, sandbox) and `run_graph_plan.rs` unit tests; stub agent `exit 1`.

## Verification

- [ ] `bash scripts/verify.sh`
