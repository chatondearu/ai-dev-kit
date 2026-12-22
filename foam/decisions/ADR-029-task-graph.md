# ADR-029 — The task graph lives in the event log

- **Status**: accepted (2026-12-19, with slice #677: `task.*` commands, `tasks` / `board` projections, digest v2)
- **Date**: 2026-12-18
- **Tags**: #architecture #cdamux #autonomy
- **Supersedes**: [[ADR-005-cda-graph-orchestration|ADR-005]] §2 (graph file) and §4 ("execution stays in bash")
- **Amends**: [[ADR-021-cdamux-live-board|ADR-021]] (the board is a projection of tasks)

## Context

Graph state lives in `runs/<id>.json`, written by `orch.sh`; a chat request, a Ready card and a graph-plan node are three different objects. No surveyed system ships a DAG with dependency edges as a first-class object (audit §6); ours must stay small. It depends on the event log of [[ADR-027-event-log-source-of-truth|ADR-027]].

## Decision

Owner decisions of 2026-12-18:

1. **Tasks and edges are events** (`task.create`, `task.edge`, `task.update`, `task.claim`, `task.steer`; payloads as in audit §5.1). `cdamux task create|update|edge|claim|steer|plan` is the write surface.
2. **Task id = ULID** with `github_issue` and `card` as attributes. A task exists without GitHub and across neomind; the foam card slug is not the id.
3. **Projections**: `tasks` (the graph) and `board` (tasks + `board.card`); `runs/*.json` stay as a cache of the same shape for Fleet compat. `Blocked by:` is parsed once, at `task.create`, into a `depends` edge.
4. **`digest` v2** reads the projections: one row per worker with intent, PR and checks, awaiting, `reply_to`.
5. **Git stays the cross-machine truth for content** (foam cards, PRs); the log records what the system observed.
6. Execution moves to Rust later (`cdamux run` epic); until then `orch.sh` writes `task.*` events through `lib/log.sh`.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Task id = foam card slug | Breaks without GitHub / foam and across projects |
| Keep the graph in `runs/*.json` | A second store, the problem [[ADR-027-event-log-source-of-truth|ADR-027]] removes |
| Flat task list, no edges | Loses frontier gating and `aggregates` (integrator) |

## Consequences

- **Positive**: a chat request and a Ready card are one object; the board and the graph tab are readers.
- **Negative**: `graph-plan.schema.json` gains `deps[]`; the run JSON becomes a derived shape to keep compatible.
- **Constraint**: slice 5 starts after the log of slice 1 is merged.

## References

- Issue [#677](https://github.com/chatondearu/ai-dev-kit/issues/677), plan [[../archive/plans/PLAN-677-task-graph-projections|PLAN-677]]
- `cdamux/crates/cdamux-core/src/orch_graph.rs`, `skills/core/cda-graph/templates/graph-plan.schema.json`
