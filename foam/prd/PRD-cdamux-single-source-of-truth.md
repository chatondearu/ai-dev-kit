# PRD — cdamux single source of truth (roadmap slices 1–5)

- **Status**: approved
- **GitHub**: [#673](https://github.com/chatondearu/ai-dev-kit/issues/673), [#674](https://github.com/chatondearu/ai-dev-kit/issues/674), [#675](https://github.com/chatondearu/ai-dev-kit/issues/675), [#676](https://github.com/chatondearu/ai-dev-kit/issues/676), [#677](https://github.com/chatondearu/ai-dev-kit/issues/677); epics #678–#682
- **Date**: 2026-12-18
- **Tags**: #product #cdamux

## Problem

The owner's agent system spends its effort on protection by spelling (1 186 guard denials, 79 % of worker asks), keeps state in 13 places with fixtures in the live store, injects ~39 KB of rules per session, and runs two orchestration engines. Source: [[../research/system-audit-2026-12-18|system audit]].

## Goals

- [ ] One append-only event log is the single source of truth; agents, runs, inbox, board and graph are projections; UIs are readers (slice 1, #673).
- [ ] Any agent CLI runs inside one client-agnostic, effect-based sandbox (slice 2, #674).
- [ ] The live store holds no fixtures and tests are hermetic (slice 3, #675).
- [ ] Always-injected rules fall from ~39 KB to a small budget (slice 4, #676).
- [ ] One task graph on the log; chat request and Ready card are the same object (slice 5, #677).

## Non-goals

- Implementing adapters, `cdamux run`, `cdamux merge`, orch.sh parity or removal now: one epic each (#678–#682), planned when reached.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Owner | Reads one digest row per worker (intent, PR, cost, awaiting) after being away |
| Worker (any CLI) | Runs `grep`, `git log` freely; cannot write outside the worktree or reach the network except via the broker |
| Orchestrator | Reads `cdamux digest` instead of three calls plus `jq` |

## Requirements

### Functional

- [ ] Decisions below hold as written in [[../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]], [[../decisions/ADR-029-task-graph|ADR-029]].

### Non-functional

- [ ] Writers fail open within 500 ms; readers never lock.
- [ ] Slices 1–4 are disjoint by path (`cdamux-core/src/{events,state,msg}.rs` · `worker_sandbox.rs` + `cda-hook` · tests · `rules/` + `AGENTS.md`) and can be four workers at once; slice 5 follows slice 1.

## Owner decisions (2026-12-18)

Audit §10, all "recommended" options accepted:

| # | Decision |
| - | -------- |
| 1 | Client sandboxes run inside the cdamux sandbox |
| 2 | `gh` and token outside the sandbox; `cdamux worker push|fetch|pr-create` the only network git; GitHub ruleset as backstop |
| 3 | `inbox/*.jsonl` kept as a cache projection of the log |
| 4 | Log retention 30 days + open-task coverage; snapshot every 500 events and per writer |
| 5 | Task id = ULID with `github_issue` / `card` attributes |
| 6 | ACP adapter first, native adapters after |
| 7 | Independent reviewer above 50 changed lines or on risk paths |
| 8 | ADHD + KISS stay always-on, compressed |

Decided earlier: one engine (full cdamux; orch.sh ported, then shimmed, then removed), client-agnostic boundary, every agent CLI first-class, task graph + append-only event stream as single source of truth with UIs as readers.

## Related project memory

- ADRs: [[../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]], [[../decisions/ADR-029-task-graph|ADR-029]]
- Research: [[../research/system-audit-2026-12-18|system-audit-2026-12-18]]

## Open questions

1. None for slices 1–5. Epic-level ADRs (030 adapters, 031 `cdamux run`) are written when those epics are planned.

## Success metrics

- Session preamble <= 10 KB; guard-caused asks < 10 % of asks; `$CDAMUX_HOME` fixture count 0; every worker row in `digest` shows PR and cost.

## Implementation pointer

[[../archive/plans/PLAN-673-event-log-v2|PLAN-673]] · [[../plans/PLAN-674-effect-based-boundary|PLAN-674]] · [[../archive/plans/PLAN-677-task-graph-projections|PLAN-677]] · slices #675 and #676 use their issue brief (fast lane).
