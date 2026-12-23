# ADR-031 — `cdamux run`: the worker loop moves to Rust

- **Status**: accepted
- **Date**: 2026-12-19 (accepted 2026-12-20, slice #728 of epic #679: end-to-end acceptance in `cdamux/crates/cdamux-cli/tests/run_cli.rs`)
- **Tags**: #architecture #cdamux #autonomy
- **Supersedes in part**: [[ADR-020-orch-run-liveness|ADR-020]] — decision 3 and the silence amendments (2026-12-15, 2026-12-19) are replaced by §6; decision 5 (heartbeat) and the 2026-12-07 `kind=error` notices are ported unchanged (§9); decision 4 and the 2026-12-11 queue amendment go to [[ADR-032-cdamux-merge-locks-queue|ADR-032]]; decisions 1–2 are untouched. Supersedes [[ADR-024-failure-class-and-tiers|ADR-024]] §6 only as to the channel (steer file → event); its one-steer limit is kept (§5). Keeps ADR-024 §2–§5 and [[ADR-026-heavy-verify-lock|ADR-026]].

## Context

The loop that turns an issue into a verified PR exists only in bash (`orch.sh`, `lib/graph.sh`, `lib/verify.sh`, `lib/agents.sh`, `lib/heavy-lock.sh`). It cannot use the adapters of [[ADR-030-agent-adapters|ADR-030]], the task graph of [[ADR-029-task-graph|ADR-029]] or the log of [[ADR-027-event-log-source-of-truth|ADR-027]] except through a thin shell shim, and it carries two silence timers (a 900 s graph watchdog and the interactive `stuck.rs`) and a steer file. `docs/architecture.md` states "execution stays in orch.sh" ([[ADR-005-cda-graph-orchestration|ADR-005]]); the owner decided on 2026-12-18 that cdamux is the one engine (audit §10, decision 7).

## Decision

Planned 2026-12-19 from owner decision 7 and audit §7 rows 5–12:

1. **`cdamux run --repo R --issue N`** runs one issue from a worktree to an opened PR: implement, verify, fix, open PR. No review gate, no CI wait, no merge (those are epics #681 and #680). `orch.sh` stays the shipping engine until epic #681.
2. **A run is a task.** The loop appends `task.*`, `agent.*`, `verify.*` and `run.*` events first, then acts; `runs/<id>.json` is a projection cache.
3. **Verify** resolves as today (`ORCH_VERIFY` > AGENTS.md levels > `.cda/verify.toml` > heuristics > fail closed) through `cdamux verify`, with levels `slice|pr|gate`, an untrusted allowlist and a failure class on `verify.end`. Heavy slots keep their files (ADR-026) and add `lock{heavy}` events.
4. **Failure class decides** (ADR-024 §2 kept). Two vocabularies, no shared word: an agent that exits non-zero without `.orch/agent-ok` is `agent.exit.class=infra` (stop, rc 4); a product verify failure is `quality` (one retry at the same tier, then stop); a verify failure of class `hostlab` (the bash classes lab-up, lab-down, compose, containers) is blocked, rc 5, not retried. The loop never raises the tier; the parent chooses. `agent.exit.class` ∈ `ok|infra|quality|steered|silent|killed`; `verify.end.class` ∈ `ok|product|hostlab`. A failed grounding verifier is not handled here: it belongs to epic #681 (audit §7 row 14), where ADR-024's "verifier failed → quality" is ported.
5. **Steer is an event** (`task.steer`, supersedes ADR-024 §6): consumed only while an implement or fix agent runs, once per run, same tier, `## Correction` section. A second steer stops the run with `steered twice; parent decides`, rc 4, as `lib/graph.sh` does today (ADR-024 §6); it is not ignored. `.orch/run/<wid>.steer` stays as a watched shim.
6. **One watchdog** (supersedes ADR-020): activity is any of `tool.call` events, pane or log bytes, worktree edits; per-phase thresholds in one table, used by the loop and `stuck.rs`; a heavy-slot wait pauses the clock.
7. **Tier and client per role** resolve in Rust (`--tier`, `--tier-<role>`, `--client-<role>`; env names kept); launch goes through the adapter. Amended 2026-12-23 (#976): `planner` and `research` are roles too, and `reviewer` and `verifier` have their own rule ([[ADR-024-failure-class-and-tiers|ADR-024]] §4).
8. **Contract kept** through the transition: `ORCH_*` env names, loop exit codes 0/4/5/6/7, `tiers.tsv`, `$CDAMUX_HOME/heavy/`.
9. **Heartbeat and blocked notices ported unchanged** (ADR-020 decision 5 and the 2026-12-07 amendment): a print-mode run with `CDAMUX_AGENT_ID` set sends its parent a `kind=report` every `ORCH_HEARTBEAT_SECS` (default 300) naming the phase; `blocked` and `error` end notices stay `kind=error`. No parent, no heartbeat. Slice #724.

## Acceptance notes (2026-12-20)

- Decision 5: `cdamux run` ends a steered run with rc 4; rc 7 stays the `orch.sh` loop code and `run_steer::RC_STEERED` serves the `.steer` shim only.
- Decision 1: the run lock, the job queue and `--queue` are [[ADR-032-cdamux-merge-locks-queue|ADR-032]] (accepted 2026-12-21, epic #680): `cdamux run` takes the run lock and exits 75 when it is held. The change to [[ADR-002-orch-auto-and-fast-lane|ADR-002]]'s one-run-per-repo rule is stated there.
- [[ADR-024-failure-class-and-tiers|ADR-024]] §2 (classes) and §3 (tier table) and [[ADR-026-heavy-verify-lock|ADR-026]] are kept unchanged.
- Operator reference: `cdamux/docs/run.md`.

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

- Issue [#679](https://github.com/chatondearu/ai-dev-kit/issues/679), plan [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679]], PRD [[../archive/prd/PRD-679-cdamux-run-core|PRD-679]]
- `foam/research/system-audit-2026-12-18.md` §7, §9
- `skills/core/cda-dev/scripts/{orch.sh,lib/graph.sh,lib/verify.sh,lib/agents.sh,lib/heavy-lock.sh}`
