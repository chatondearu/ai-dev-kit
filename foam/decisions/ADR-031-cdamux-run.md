# ADR-031 — `cdamux run`: the worker loop moves to Rust

- **Status**: proposed
- **Date**: 2026-12-19
- **Tags**: #architecture #cdamux #autonomy
- **Supersedes**: [[ADR-020-orch-run-liveness|ADR-020]] (two silence timers, liveness) and [[ADR-024-failure-class-and-tiers|ADR-024]] §6 (steer file channel). Keeps ADR-024 §2–§5 and [[ADR-026-heavy-verify-lock|ADR-026]]. The run lock of [[ADR-002-orch-auto-and-fast-lane|ADR-002]] is superseded in [[ADR-032-cdamux-merge-locks-queue|ADR-032]].

## Context

The loop that turns an issue into a verified PR exists only in bash (`orch.sh`, `lib/graph.sh`, `lib/verify.sh`, `lib/agents.sh`, `lib/heavy-lock.sh`). It cannot use the adapters of [[ADR-030-agent-adapters|ADR-030]], the task graph of [[ADR-029-task-graph|ADR-029]] or the log of [[ADR-027-event-log-source-of-truth|ADR-027]] except through a thin shell shim, and it carries two silence timers (a 900 s graph watchdog and the interactive `stuck.rs`) and a steer file. `docs/architecture.md` states "execution stays in orch.sh" ([[ADR-005-cda-graph-orchestration|ADR-005]]); the owner decided on 2026-12-18 that cdamux is the one engine (audit §10, decision 7).

## Decision

Planned 2026-12-19 from owner decision 7 and audit §7 rows 5–12:

1. **`cdamux run --repo R --issue N`** runs one issue from a worktree to an opened PR: implement, verify, fix, open PR. No review gate, no CI wait, no merge (those are epics #681 and #680). `orch.sh` stays the shipping engine until epic #681.
2. **A run is a task.** The loop appends `task.*`, `agent.*`, `verify.*` and `run.*` events first, then acts; `runs/<id>.json` is a projection cache.
3. **Verify** resolves as today (`ORCH_VERIFY` > AGENTS.md levels > `.cda/verify.toml` > heuristics > fail closed) through `cdamux verify`, with levels `slice|pr|gate`, an untrusted allowlist and a failure class on `verify.end`. Heavy slots keep their files (ADR-026) and add `lock{heavy}` events.
4. **Failure class decides** (ADR-024 §2 kept): `infra` stops, `quality` retries once at the same tier, host-lab verify is blocked. The loop never raises the tier; the parent chooses. `agent.exit.class` ∈ `ok|infra|quality|steered|silent|killed`.
5. **Steer is an event** (`task.steer`, supersedes ADR-024 §6): consumed only while an implement or fix agent runs, once per run, same tier, `## Correction` section. `.orch/run/<wid>.steer` stays as a watched shim.
6. **One watchdog** (supersedes ADR-020): activity is any of `tool.call` events, pane or log bytes, worktree edits; per-phase thresholds in one table, used by the loop and `stuck.rs`; a heavy-slot wait pauses the clock.
7. **Tier and client per role** resolve in Rust (`--tier`, `--tier-<role>`, `--client-<role>`; env names kept); launch goes through the adapter.
8. **Contract kept** through the transition: `ORCH_*` env names, loop exit codes 0/4/5/6/7, `tiers.tsv`, `$CDAMUX_HOME/heavy/`.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep the loop in bash, wrap it | Two languages for one state machine; adapters and events stay out of reach |
| Port everything in one PR | The core is risk H; one row per PR with its bash test as fixture |
| Keep two silence timers | Two definitions of silent already caused #522, #669 |
| Let the loop escalate tiers | Spent a Max window on the wrong signal (ADR-024) |

## Consequences

- **Positive**: one engine and one language for the loop; every step is an event; the bash tests become Rust fixtures.
- **Negative**: two engines coexist until epic #681 (shared slot files and `.steer` contract to maintain); the translation is long.
- **Constraint**: needs #673 (log), #677 (task graph) and #678 (adapters: #695, #697).

## References

- Issue [#679](https://github.com/chatondearu/ai-dev-kit/issues/679), plan [[../plans/PLAN-679-cdamux-run-core|PLAN-679]], PRD [[../prd/PRD-679-cdamux-run-core|PRD-679]]
- `foam/research/system-audit-2026-12-18.md` §7, §9
- `skills/core/cda-dev/scripts/{orch.sh,lib/graph.sh,lib/verify.sh,lib/agents.sh,lib/heavy-lock.sh}`
