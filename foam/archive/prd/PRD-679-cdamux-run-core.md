# PRD-679 — `cdamux run` core: port the orch.sh worker loop

- **Status**: shipped (slices #720–#728 and #880; ADR-031 accepted 2026-12-20)
- **GitHub**: [#679](https://github.com/chatondearu/ai-dev-kit/issues/679)
- **Date**: 2026-12-19
- **Tags**: #product #cdamux #autonomy

## Problem

The loop that turns an issue into a verified PR lives only in bash (`orch.sh`, `lib/graph.sh`, `lib/verify.sh`, `lib/agents.sh`, `lib/heavy-lock.sh`: about 2 400 lines and 50 test files). It writes the log only through a thin `lib/log.sh` (epic #673), cannot use the adapters of epic #678, and keeps two silence timers, a steer file and a failure-class table that Rust cannot see. Every later step (merge, parity, removal) needs the loop in Rust first. Source: [[../../research/system-audit-2026-12-18|system audit]] §7 rows 5–12, §9 slice 7.

## Goals

- [ ] `cdamux run --repo R --issue N` takes one issue from a worktree to an opened PR: implement, verify, fix, open the PR. No review gate, no CI wait, no merge.
- [ ] Verify resolution is byte-compatible with `lib/verify.sh`, with levels, untrusted allowlist, failure class and heavy slots (ADR-026 kept).
- [ ] Failure class decides the next step (ADR-024 §2); steer is an event; one watchdog replaces two timers; tiers and clients resolve per role; launch goes through the adapters.
- [ ] Each ported row ships with the bash test of the same feature translated to Rust.
- [ ] `orch.sh` keeps shipping, untouched, until epic #681.

## Non-goals

- Review gate, grounding verifier (and its failure class), integrator, frontier, fast-lane brief, PR watch, pr-fix, gate-batch, `--watch`, reconcile (epic #681, rows 13–18, 22–25).
- Run lock, job queue and merge (epic #680).
- Deleting or shimming `orch.sh` and its libraries (epics #681, #682).
- New tier table content, new retry policy, new thresholds: ported as they are.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Orchestrator | Runs one issue with `cdamux run` and reads its progress as `task.*`, `agent.*`, `verify.*` events instead of `.orch/run/*` files |
| Owner | Sees the same rc, class and blocked/stopped reasons as the bash loop, so existing habits and docs hold |
| Maintainer | Changes the loop in one language, with the old test suite as fixtures |
| Parent script | Steers a running worker with `cdamux task steer`; the `.steer` file keeps working |

## Requirements

### Functional

- [ ] Decisions of [[../../decisions/ADR-031-cdamux-run|ADR-031]] hold as written.
- [ ] Verify precedence: `ORCH_VERIFY` > AGENTS.md levels > `.cda/verify.toml` > heuristics > fail closed.
- [ ] Loop exit codes 0 / 4 / 5 / 6 / 7 and their reasons are the bash ones; `agent.exit.class` ∈ `ok|infra|quality|steered|silent|killed`; `verify.end.class` ∈ `ok|product|hostlab` (no shared word with the agent `infra`).
- [ ] A second steer stops the run (`steered twice; parent decides`, rc 4), as `lib/graph.sh` does; unchanged behaviour.
- [ ] Heartbeat (`ORCH_HEARTBEAT_SECS`, default 300) and `kind=error` blocked notices ported unchanged (ADR-031 §9).
- [ ] Contract names kept: `ORCH_*` env, `.orch/run/<wid>.steer`, `tiers.tsv`, `$CDAMUX_HOME/heavy/` slot files.

### Non-functional

- [ ] Every append goes through the single append path of ADR-027 and is fail-open.
- [ ] A PR passing about 1 500 lines is split by row.
- [ ] Tests use a stub agent and a throwaway tmux server (`TMUX_TMPDIR`), never the live one.

## Related project memory

- ADRs: [[../../decisions/ADR-031-cdamux-run|ADR-031]], [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../../decisions/ADR-028-effect-based-worker-boundary|ADR-028]], [[../../decisions/ADR-029-task-graph|ADR-029]], [[../../decisions/ADR-030-agent-adapters|ADR-030]], [[../../decisions/ADR-020-orch-run-liveness|ADR-020]], [[../../decisions/ADR-024-failure-class-and-tiers|ADR-024]], [[../../decisions/ADR-026-heavy-verify-lock|ADR-026]]
- PRD: [[PRD-cdamux-single-source-of-truth|PRD cdamux single source of truth]], [[PRD-678-agent-adapter-acp|PRD-678]]
- Research: [[../../research/system-audit-2026-12-18|system-audit-2026-12-18]]

## Open questions

1. Whether `cdamux run` opens the PR itself or only the helper-driven agent step does: planned default is the bounded "commit, push, open PR" agent step of `orch.sh` (#374), through the worker helpers; settled in slice #724.
2. Whether `stuck.rs` and the loop share one detector object or one threshold table: planned default is one detector, one table (slice #727).

## Success metrics

- `cdamux run` passes every translated case of the loop, verify, agents, heavy-lock and silent-graph tests.
- A run's log folds to the same graph the bash run wrote to `runs/<id>.json`.

## Implementation pointer

[[../plans/PLAN-679-cdamux-run-core|PLAN-679]] — slices #720–#728.
