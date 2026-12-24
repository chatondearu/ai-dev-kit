# PRD-678 — AgentAdapter trait, ACP adapter and usage capture

- **Status**: shipped
- **GitHub**: [#678](https://github.com/chatondearu/ai-dev-kit/issues/678)
- **Date**: 2026-12-19
- **Tags**: #product #cdamux

## Problem

Six clients are special-cased in six `match` sites (`spawn.rs`, `worker.rs` x3, `restore.rs`, `GUARDED_CLIENTS`); adding a client means touching all of them, and the clients the owner wants first-class (factory, gemini, and every ACP CLI such as goose and copilot) have no path (amp runs as `amp -x --stream-json`, not ACP: out of scope, follow-up). Nothing records what a worker costs: no `usage` event exists, so the digest cannot show cost and the owner cannot see where tokens go. Source: [[../../research/system-audit-2026-12-18|system audit]] §5.3, §9 slice 6.

## Goals

- [ ] One `AgentAdapter` trait; a client is one file; the six `match` sites are gone.
- [ ] An ACP adapter runs any ACP CLI as a worker (owner decision 6: ACP first, native after).
- [ ] Native claude, codex, factory and gemini adapters add cost, hooks and sandbox flags on top.
- [ ] Every turn of every adapter that reports it leaves one `usage` event; a `cost` projection and `cdamux cost` answer "what did this agent, task, day cost".

## Non-goals

- `cdamux run` and its worker loop (#679), merge (#680), orch.sh parity and removal (#681, #682).
- Amp (`amp -x --stream-json`, audit §5.3; no ACP path): follow-up. Native adapters for goose, copilot: they use `acp`.
- Budget enforcement (`--max-budget-usd` stays a capability flag, not a policy here).

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Owner | Reads cost per worker, task and day without opening a client's own UI |
| Owner | Points a worker at a new ACP CLI by adding one `[agents.<name>]` block, no Rust change |
| Orchestrator | Spawns, resumes and tiers any client through one call path |
| Maintainer | Adds a client by writing one adapter file |

## Requirements

### Functional

- [ ] Decisions of [[../../decisions/ADR-030-agent-adapters|ADR-030]] hold as written.
- [ ] `usage` events validate against the audit §5.1 schema; `unit` is one of `usd|tokens|credits|acu`.
- [ ] Parsers ignore unknown fields and event types; a missing usage block yields no event, not an error.

### Non-functional

- [ ] No behaviour change for the six existing clients in slice 1 (golden tests).
- [ ] Adapter appends are fail-open and use the single append path of ADR-027.
- [ ] Native sandbox flags stack inside the cdamux sandbox (ADR-028 decision 1).

## Related project memory

- ADRs: [[../../decisions/ADR-030-agent-adapters|ADR-030]], [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../../decisions/ADR-028-effect-based-worker-boundary|ADR-028]], [[../../decisions/ADR-029-task-graph|ADR-029]]
- PRD: [[PRD-cdamux-single-source-of-truth|PRD cdamux single source of truth]]
- Research: [[../../research/system-audit-2026-12-18|system-audit-2026-12-18]]

## Open questions

1. How a wake line reaches an ACP worker: planned default is a `session/prompt` turn through the pane bridge (slice 6, #701); settled there if a live ACP CLI disagrees.
2. Whether ACP permission requests inside the sandbox are always allowed: planned default yes (the sandbox is the boundary, ADR-028), outside the write set deny.

## Success metrics

- Adding a client touches one adapter file plus its fixtures.
- `cdamux cost --by agent` accounts for every worker turn of a claude, codex, factory or ACP worker.

## Implementation pointer

[[../plans/PLAN-678-agent-adapter-acp|PLAN-678]] — slices #695, #696, #697, #699, #700, #701, #702, #703, #704, #705.
