# PLAN-906 — `cdamux run` flag parity with `orch.sh`

- **Status**: draft
- **PRD**: [[../prd/PRD-681-orch-parity-shim|PRD-681]]
- **GitHub**: [#906](https://github.com/chatondearu/ai-dev-kit/issues/906) (blocks #760)
- **Date**: 2026-12-21

## Summary

Repeated `--issue`, `--graph-plan`, `--sandbox`, `--fail-fast`, `--force-clean`.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | Flags keep bash behaviour and exit codes; a dropped one is recorded there |
| [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Never weaken the worker boundary |
| [[../decisions/ADR-029-task-graph|ADR-029]] | Graph plan goes through `task plan` edges |

## Technical approach

Multi-issue reuses the pool of `run_drain.rs` (own ids vs queued jobs) and the integrator of `grounding.rs`. Graph plan: `task plan`, then run ready tasks by frontier, then the issue run. Sandbox: verify is not wrapped today; decide wrap vs documented drop first.

## Tasks

- [ ] Decide `--sandbox` (wrap verify, or amend ADR-033)
- [ ] Repeated `--issue`, `--fail-fast`, summary
- [ ] `--graph-plan`
- [ ] `--force-clean`

One PR per task group if the diff grows large.

## Test plan

- [ ] Translate the multi-issue and `test_graph_plan*.sh` cases; stub agents with hard timeouts.

## Verification

- [ ] `bash scripts/verify.sh`
