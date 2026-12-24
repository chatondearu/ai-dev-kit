# ADR-030 — Agent adapters: one trait per client, ACP first

- **Status**: accepted (2026-12-20, slices #695-#704 shipped)
- **Date**: 2026-12-19
- **Tags**: #architecture #cdamux #autonomy #cost
- **Amends**: [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] §2.4 (client candidates) and §7 (tier table). [[ADR-011-cdamux-unified-state-model|ADR-011]] §1 (new names `factory`, `gemini`, `acp` are additive, existing names unchanged) and [[ADR-024-failure-class-and-tiers|ADR-024]] §3 (factory and gemini rows added, existing rows unchanged) are not amended.

## Context

Client behaviour is spread over six `match` sites (`spawn.rs`, `worker.rs` x3, `restore.rs`, `GUARDED_CLIENTS`). A new client costs a change in every one, and no site records usage or cost. ACP (`session/new|load|prompt`, `session/update`, `session/request_permission`) is spoken by claude-agent-acp, codex-acp, gemini, opencode, goose, copilot and grok, so one protocol client reaches seven clients (audit §5.3). It depends on the event log of [[ADR-027-event-log-source-of-truth|ADR-027]] and stacks native sandboxes inside [[ADR-028-effect-based-worker-boundary|ADR-028]].

## Decision

Owner decision 6 (2026-12-18), planned 2026-12-19:

1. **One trait, one file per client.** `AgentAdapter`: `name`, `detect`, `capabilities`, `spawn`, `resume`, `tier_flags`, `hooks`, `sandbox`, `parse`, `usage`, `git_policy` (audit §5.3). The registry is keyed by the persisted product name; the six `match` sites and `GUARDED_CLIENTS` are deleted.
2. **ACP adapter first.** A generic `acp` client runs any ACP CLI from an `[agents.<name>]` block. Native adapters (claude, codex, factory, gemini) come after and only add cost, hooks or sandbox flags.
3. **`usage` is an event.** One per turn when the client reports it: `input, cached, output, unit (usd|tokens|credits|acu), amount?, source (result|hook|estimate)`. `cost` is a projection by agent, task and day. Clients that report tokens only (codex) get `amount` from a price table and `source: estimate`.
4. **Native sandboxes stack inside** the cdamux sandbox through `sandbox()` (ADR-028 decision 1).
5. **Pane heuristics stay the last resort**, used only for a client whose `capabilities()` report neither hooks nor a stream.
6. **New persisted names** `factory`, `gemini`, `acp` are additive to ADR-011 §1; existing names do not change.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Native adapters first | Seven clients wait; each needs its own parser and hooks (decision 6) |
| Keep the `match` sites and add arms | Every new client edits six places; usage capture has no home |
| Derive cost only in a report script | A second store; cost belongs on the log (ADR-027) |

## Consequences

- **Positive**: a client is one file; cost is visible per agent, task and day; any ACP CLI works without Rust changes.
- **Negative**: price table to maintain; ACP bridge adds a process per ACP worker; vendor stream schemas drift.
- **Constraint**: needs #673 (log) for events and #685–#688 (boundary) before the `worker.rs` sites collapse (#697).

## References

- Issue [#678](https://github.com/chatondearu/ai-dev-kit/issues/678), plan [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678]], PRD [[../archive/prd/PRD-678-agent-adapter-acp|PRD-678]]
- `foam/research/system-audit-2026-12-18.md` §5.3, §9
- `cdamux/crates/cdamux-core/src/{spawn,restore,worker,tiers,client_name}.rs`
