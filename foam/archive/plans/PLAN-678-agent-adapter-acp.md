# PLAN-678 — AgentAdapter trait, ACP adapter and usage capture

- **Status**: done
- **PRD**: [[../prd/PRD-678-agent-adapter-acp|PRD-678]]
- **GitHub**: [#678](https://github.com/chatondearu/ai-dev-kit/issues/678) — slices #695–#697, #699–#705
- **Date**: 2026-12-19

## Summary

One `AgentAdapter` trait with one implementation per client; the ACP adapter first (it covers seven clients), then native claude, codex, factory and gemini adapters that only add cost, hooks or sandbox flags; `usage` events, a `cost` projection and a price table. Design: audit §5.3, roadmap slice 6.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-030-agent-adapters|ADR-030]] | Proposed with this plan; amends ADR-010 §2.4 and §7, ADR-011 §1, ADR-024 §3 |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | Every adapter output is appended through `cdamux log append`; slice 1 (#673) first |
| [[../../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | `sandbox()` returns native flags stacked **inside** the cdamux sandbox; no CLI refused for lack of a guard |
| [[../../decisions/ADR-029-task-graph|ADR-029]] | `usage` carries `task` when known; `digest` v2 (#677) already reserves the cost field |
| [[../../decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] | A client inherits the parent's CLI; tiers stay one table |
| [[../../decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Persisted product names stay; new names (`factory`, `gemini`, `acp`) are additive |
| [[../../decisions/ADR-024-failure-class-and-tiers|ADR-024]] | `tiers.tsv`: factory and gemini rows added, existing rows unchanged; consumed through `tier_flags()` |
| [[../../decisions/ADR-018-message-delivery-wake-line|ADR-018]] | Wake line and hook hand-over stay the delivery path for pane clients |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `AgentAdapter` trait and registry; the six existing clients ported behaviour-for-behaviour; the client `match` sites of `spawn.rs`, `worker.rs` (x3), `restore.rs`, `GUARDED_CLIENTS` collapse into it.
- `usage` event type, price table, `cost` projection and `cdamux cost` report.
- `parse` (print-mode stream → events) and `usage` for claude, codex, factory, gemini; ACP client for the generic `acp` client.
- New clients `factory` (droid), `gemini`, `acp` registered in `client_name.rs`, tiers table and docs.
- Pane heuristics (`(y/n)`, trailing `?`) kept as the last resort for a client whose `capabilities()` report neither hooks nor a stream.

### Out of scope

- `cdamux run` and the worker loop that consumes `parse` (epic #679); `cdamux merge` (#680); orch.sh parity and removal (#681, #682).
- `--boundary t0|t1|t2` beyond the plan the sandbox needs (epic #674).
- Amp: it runs as `amp -x --stream-json` (audit §5.3), not ACP, so it has no path in this epic (follow-up). Goose and copilot native adapters: they run through `acp` (decision 6).

## Technical approach

New `cdamux-core/src/adapter/` module: `mod.rs` (trait, `Caps`, `SpawnSpec`, registry keyed by the product name of `client_name.rs`), one file per client (`claude.rs`, `codex.rs`, `grok.rs`, `cursor.rs`, `opencode.rs`, `antigravity.rs`, later `factory.rs`, `gemini.rs`, `acp.rs`). The trait is audit §5.3 minus what other epics own: `name`, `detect`, `capabilities`, `spawn`, `resume`, `tier_flags`, `hooks`, `sandbox`, `parse`, `usage`, `git_policy`. Slice 1 lands the trait with `parse`/`usage` defaulting to "unsupported" so later slices only fill them in.

Usage is one `usage` event per turn (`input, cached, output, unit usd|tokens|credits|acu, amount?, source result|hook|estimate`); `cost` is a fold over it by agent, task and day, with `amount` taken from the client when it reports money (claude usd, factory credits) and derived from `prices.tsv` when it reports tokens only (codex).

ACP: a small JSON-RPC-over-stdio client (`initialize`, `session/new|load|prompt`, `session/update`, `session/request_permission`). An ACP worker's pane runs the bridge, so wake lines still arrive as `session/prompt` turns; permission requests are answered by policy (inside the sandbox: allow, outside: deny), recorded as `tool.call` with the decision.

## Slices

One PR each. Numbers are GitHub issues; "Blocked by" lists only hard dependencies (#697 already implies #685–#687 through #688). #673 (log), #677 (task graph) and #685–#688 (boundary) are in flight: slices are designed against [[PLAN-673-event-log-v2|PLAN-673]], [[PLAN-677-task-graph-projections|PLAN-677]] and [[PLAN-674-effect-based-boundary|PLAN-674]].

| Slice | Issue | Blocked by | Tasks |
| ----- | ----- | ---------- | ----- |
| 1 | #695 | none | Trait, `Caps`, registry; port the six clients in `spawn.rs`, `restore.rs`, `tiers.rs`, `client_name.rs`, the prompt-argument site of `worker.rs`; no behaviour change |
| 2 | #696 | #673 | `usage` event + `Usage` type, `prices.tsv` (kit default + override), `proj cost`, `cdamux cost` |
| 3 | #697 | #688, #695 | `worker.rs` setup refusal and boundary wrap call `adapter.detect()` / `sandbox()`; delete `GUARDED_CLIENTS` and whatever of the per-client match #688 leaves |
| 4 | #699 | #673, #695, #696 | `parse` + `usage` contract, `cdamux adapter ingest`, Claude `stream-json` parser with real fixtures (usd from `result`) |
| 5 | #700 | #673, #695, #696 | ACP client core against a fake ACP agent: lifecycle, `session/update` → `agent.turn`, `tool.call`, `usage`, `agent.exit`; permission policy |
| 6 | #701 | #700, #697 | `acp` client: `[agents.<name>]` with `client = "acp"`, pane bridge, spawn under the sandbox, live check on one installed ACP CLI |
| 7 | #702 | #699, #697 | Codex: `exec --json` parse, `turn.completed.usage` → tokens → price table, native sandbox flags stacked, resume |
| 8 | #703 | #699, #697 | Factory (`droid`): new client name, `-o stream-json` parse, credits, Claude-style hooks reused, tier row |
| 9 | #704 | #699, #697 | Gemini native: `BeforeTool/AfterTool` hooks, stream-json parse, `--sandbox` stacked; ACP stays the fallback |
| 10 | #705 | #702, #703, #704 | ADR-030 accepted; ADR-010/011/024 amended; `client-parity.md` per adapter; `events.md` `usage` |

Order when unblocked: 1 ∥ 2, then 3 ∥ 4 ∥ 5, then 6, then 7 ∥ 8 ∥ 9, then 10. Only slice 1 (#695) can start now; slice 2 (#696) waits for #673.

## Tasks

- [x] Slice 1 (#695)
- [x] Slice 2 (#696)
- [x] Slice 3 (#697)
- [x] Slice 4 (#699)
- [x] Slice 5 (#700)
- [x] Slice 6 (#701)
- [x] Slice 7 (#702)
- [x] Slice 8 (#703): adapter, fixture, tiers; live `droid` turn is an `ask` to the maintainer
- [x] Slice 9 (#704): live `gemini` check owned by #741
- [x] Slice 10 (#705)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Slice 1 conflicts with #685–#688 rewriting `worker.rs` boundary code | Slice 1 touches no boundary function; slice 3 waits for #688 |
| Slice 1 ports `spawn.rs` while #685 wires `spawn.rs` | Merge order is not fixed: the later PR rebases onto the earlier one and re-runs the golden tests |
| #688 needs #686 merged (its Linux live check is in the final QA, PLAN-674): slices 3 and 6–10 wait on it | Schedule #686 early; slices 1, 2, 4 and 5 do not depend on it |
| Vendor stream schemas drift (Grok `streaming-json` is undocumented, `claude agents --json` unstable) | Parsers ignore unknown fields; fixtures captured from the real CLI; prefer ACP where it exists |
| ACP spec and agents move quickly | Pin the protocol version in `initialize`; the fake ACP agent is the contract test |
| No ACP-capable CLI installed on the host | Slice 6 live check names the CLI it used; otherwise the fake agent plus a documented manual check |
| Price table goes stale (codex cost is derived) | `source: estimate` on derived rows; table is a TSV the owner can override |
| New clients (factory, gemini) need binaries the maintainer may not have | Live acceptance is an `ask` to the maintainer, not a skipped test; parsers are fixture-tested |

## Test plan

- [ ] Slice 1: golden test per client for `spawn`, `resume`, `tier_flags` equal to today's strings.
- [ ] Slice 2: fold of a fixture log gives the expected cost by agent / task / day; deleting `proj/` rebuilds it.
- [ ] Slices 4, 7, 8, 9: fixture stream per client → expected `agent.turn` / `tool.call` / `usage` / `agent.exit` sequence; unknown event types ignored.
- [ ] Slice 5: fake ACP agent drives a full prompt turn including a permission request and a `usage_update`.
- [ ] Throwaway tmux server (`TMUX_TMPDIR`) for any spawn test, never the live one.

## Verification

- [ ] `bash scripts/verify.sh` on every slice
- [x] ADR-030 accepted on slice 10; ADR-010 §2.4 and §7 marked amended (ADR-011 §1 and ADR-024 §3 unchanged)
