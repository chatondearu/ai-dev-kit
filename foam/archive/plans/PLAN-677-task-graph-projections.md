# PLAN-677 — Task graph, projections and digest v2

- **Status**: done
- **PRD**: [[../../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **GitHub**: [#677](https://github.com/chatondearu/ai-dev-kit/issues/677) — blocked by [#673](https://github.com/chatondearu/ai-dev-kit/issues/673)
- **Date**: 2026-12-18

## Summary

`cdamux task ...` writes `task.*` events; `tasks` and `board` projections and `digest` v2 read them; the Fleet graph tab reads the projection; `runs/*.json` stay as cache. Design: audit §5.1.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-029-task-graph|ADR-029]] | Task id = ULID; `Blocked by:` parsed once at create; projections only |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | Everything goes through `cdamux log append`; needs slice 1 |
| [[../../decisions/ADR-021-cdamux-live-board|ADR-021]] | Board stays a projection; git cards stay the cross-machine mirror |
| [[../../decisions/ADR-016-foam-first-kanban|ADR-016]] | Card frontmatter and `foam-board.sh` semantics unchanged |

## Scope

### In scope

- `cdamux task create|update|edge|claim|steer|plan`; ULID ids; attributes `github_issue`, `card`.
- `tasks` and `board` projections; `digest` v2 (intent, PR, checks, cost field when present, awaiting, `reply_to` on `answer`).
- Fleet graph tab reads `proj tasks`; `runs/*.json` cache keeps its shape.
- `graph-plan.schema.json` gains `deps[]`; `cda-graph` skill updated.

### Out of scope

Scheduler / worker loop; cost capture; removing `.steer` (shim keeps it).

## Technical approach

`task.rs` in `cdamux-core` emits events through the appender of slice 1; `proj.rs` adds the `tasks` and `board` folds; `digest` composes agents + tasks + inbox projections. `foam-board.sh claim` calls `cdamux task claim` when cdamux is present.

## Tasks

- [x] Task event types and ULID helper (`task.rs`, `log::new_id`).
- [x] `cdamux task` subcommands incl. `plan <file>` (graph-plan to events).
- [x] `tasks` and `board` projections; cache `runs/*.json` (`proj.rs`, `proj rebuild`). The `proj` snapshot fold of slice 1 is still a follow-up: these folds read the log directly.
- [x] `digest` v2 and `reply_to` on `answer`.
- [x] Fleet graph tab on the projection (fallback when `runs/<id>.json` is absent).
- [x] Schema `deps[]`; skill docs. `orch.sh` does not read `deps` yet (scheduler is out of scope).

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Run JSON consumers break | Golden fixture of the old shape |
| Two writers claim one card | `task.claim` with lease under the append lock; card status is the git mirror |

## Test plan

- [x] `task plan` of a fixture graph yields expected tasks and edges.
- [x] Rebuild from empty caches renders the same graph tab data.
- [x] `Blocked by:` gates a task until the blocker is terminal.

## Verification

- [x] `bash scripts/verify.sh`
- [x] ADR-029 accepted on merge; ADR-005 marked superseded in part
