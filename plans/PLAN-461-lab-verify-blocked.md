# PLAN-461 — fix(orch): treat lab and daemon verify failures as blocked

- **Status**: in progress
- **PRD**: [[../prd/PRD-459-orch-run-liveness|PRD-459]]
- **GitHub**: [#461](https://github.com/chatondearu/ai-dev-kit/issues/461)
- **Date**: 2026-12-03

## Summary

When verify fails because the host lab is down, graph-fix spends its budget
asking an agent to edit product code. That failure becomes `blocked`, with a
parent `kind=report`, and the fix hop does not start. A real test failure in
the same command still enters graph-fix.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] | Lab / compose / daemon step → `blocked` + `kind=report`; product failures still fix |
| [[../foam/decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] | A missing verify command stays `blocked`; do not weaken that gate |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Parent text for this case is `kind=report`, not the blocked-phase `kind=error` mapping |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Classify the failing step after verify returns non-zero, before the next fix hop
- Classes: lab up, lab down, compose, missing containers, podman or docker daemon unavailable
- Parent report names the class and the issue id
- Tests for an infra-shaped log and a product-test failure

### Out of scope

- Starting or repairing podman, compose, or a neomind lab
- Marking every non-zero `ci-local` as infrastructure
- Changing which verify command a repo declares

## Technical approach

One classifier reads the verify result (command plus captured log) and returns
infra or product. The worker loop calls it only on a non-zero verify. Infra
sets the issue `blocked`, sends `kind=report`, and returns. Product keeps the
current fix prompt. Unknown text stays product, so a new test failure is not
silently blocked. Record the class in `doc/orchestration.md` in one sentence.

## Tasks

- [x] Infra class covers lab up, lab down, compose, missing containers, and a missing podman or docker daemon
- [x] That class does not match a failing product test that merely mentions a container in passing
- [x] On infra: issue phase `blocked`, one parent `kind=report`, no following `graph fix` hop
- [x] On product: the next hop is still `graph fix` within the existing iteration budget
- [x] Tests feed a lab-up log (check script green, ci-local failed on lab up) and a failing test log

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A substring such as `docker` inside a unit test blocks a real bug | Match the failing step, not any log line that names a runtime |
| The blocked-phase mapper emits `kind=error` and drops the report | Send `kind=report` on this path itself |

## Test plan

Seam: the classifier, and the worker loop's choice of the next hop.

- [x] Lab-up failure → `blocked`, report recorded, fix hop not scheduled
- [x] Failing test → fix hop scheduled
- [x] Empty or unreadable log → product (today's loop), not infra

## Verification

- [x] `bash scripts/verify.sh`
- [x] Operator doc one-liner: a lab-step verify failure is `blocked` (doc path the kit already uses for orch)
