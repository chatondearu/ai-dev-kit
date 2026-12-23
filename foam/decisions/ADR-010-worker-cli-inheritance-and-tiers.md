# ADR-010 — Worker CLI inheritance and tiers

- **Status**: accepted
- **Date**: 2026-11-10
- **Tags**: #architecture #tooling #autonomy #cost

## Context

`orch.sh` picked the first agent CLI on `PATH` (`agent`, `cursor-agent`, `claude`,
`opencode`). A run started from a Claude Code session could spawn Cursor workers
(observed on the maintainer's Mac). Epic
[#206](https://github.com/chatondearu/ai-dev-kit/issues/206)
([[../prd/PRD-206-cli-inheritance-tiers|PRD-206]]) wants workers on the CLI of the
session that launched the run, with explicit overrides per role.

## Decision

1. **Roles**: `worker`, `reviewer`, `verifier`, `integrator`, `pr-fix`. Each
   `orch_agent_run` call site passes its role as `ORCH_ROLE` (default `worker`; the
   pr-fix loop runs with `ORCH_ROLE=pr-fix`).
2. **Resolution order** (`orch_resolve_agent <role>` in `lib/agents.sh`), first hit wins:
   1. `ORCH_AGENT_<ROLE>` (upper case, `-` → `_`, e.g. `ORCH_AGENT_PR_FIX`) — `role-override`
   2. `ORCH_AGENT` / `--agent` — `override`
   3. parent CLI — `parent`: env markers first (`CLAUDECODE=1` → `claude`;
      `CODEX_THREAD_ID` / `CODEX_SESSION_ID` → `codex`; `CURSOR_INVOKED_AS`, set by the
      cursor-agent launcher → `agent` / `cursor-agent` / `grok`), else the nearest ancestor
      process whose `comm`, interpreter or script basename is `claude`, `agent`,
      `cursor-agent`, `grok`, `opencode` or `codex`. Accepted only if that CLI is on `PATH`.
   4. first of `claude`, `agent`, `cursor-agent`, `grok`, `opencode`, `agy` on `PATH` — `path`
3. **Session translation**: the session agent turns a user request ("verifier en
   codex", "tout en cursor") into `ORCH_AGENT*` env on the `orch.sh` command line;
   otherwise it sets nothing and inheritance applies.
4. **AFK requires an explicit CLI**: `orch-auto.sh` has no parent session, so it exits
   2 when `ORCH_AGENT` is empty (amends [[ADR-002-orch-auto-and-fast-lane|ADR-002]]).
5. **Visibility**: `orch.sh --dry-run` prints `agent[<role>]: <cli> (<source>)` per role.
6. `codex` runs as `codex exec -` (prompt on stdin). Permission flags of every CLI:
   [[ADR-019-worker-permission-boundary|ADR-019]] (no bypass flag; superseded 2026-11-23).

### Tiers (#208)

7. **Tier table**: `skills/core/cda-dev/config/tiers.tsv` maps `cli<TAB>tier<TAB>flags`
   for `claude`, `cursor` (`agent` / `cursor-agent` / `grok`), `opencode` and `codex`; tiers are
   `small`, `medium`, `large`. `ORCH_TIERS_FILE` replaces the whole table; a missing or
   unreadable file is an error (`orch.sh` exits 2), never a silent fallback. opencode
   and codex rows are marked unverified until run on the maintainer host.
   Amended 2026-12-23 (#978, [[../research/tier-policy-2026-12|tier policy]] § c.4):
   every client block carries a dated verified or unverified comment.
   - `codex`: `gpt-6-luna` at `high`, `gpt-6.2-sol` (medium, large), `gpt-6.3-astra` (xxl).
   - `cursor`, `grok`: `grok-4.7`, without suffix. No effort syntax is documented for
     `cursor-agent`, so `medium`, `large` and `xxl` are the same there (a raise changes
     nothing). Grok Build documents `--effort`; not added until a host run accepts it.
   - `opencode`: `provider/model#variant` replaces `--variant`.
   - `antigravity` (`agy`) takes over from `gemini`: `gemini-helium` (small, medium),
     `gemini-4-neon` (large, xxl), the effort as slug suffix, so the loop's retry does not
     raise it. The `gemini` rows stay, deprecated.
   - `factory`: each tier names a model and a `--reasoning-effort` beside `--auto`, sent
     to `droid exec` only.
   - `prices.tsv` holds one price per model (the short-prompt band); the schema of
     [[ADR-030-agent-adapters|ADR-030]] is unchanged.
8. **Tier per role** (`orch_tier_for_role`): `ORCH_TIER` (current tier, set by
   the parent) > `ORCH_TIER_<ROLE>` > default (`integrator` → `small`, `planner`
   and `research` → `large`, other roles → `medium`). Amended 2026-12-23 (#976,
   [[ADR-024-failure-class-and-tiers|ADR-024]] §4): `reviewer` ignores `ORCH_TIER`
   and never goes below `large`; `verifier` never goes below the writer's tier.
   Tiers only add flags: they never change the resolved CLI.
9. **Pinned bypass**: an agent command that already passes `--model` / `-m` gets no
   tier flags and is recorded as tier `pinned` (no role tiers, no escalation).
   Default Cursor models live in `tiers.tsv`. Putting `--model` on
   `[agents.cursor] command` is this bypass, not the source of truth.
10. **Unknown CLI**: a CLI with no row runs without flags and warns once per run.
11. **Visibility**: `cli`, `model`, `effort`, `tier` are written to the worker entry of
    `.orch/run/status.json` (the worker's own agent, not its reviewer / verifier) and to
    graph nodes of agent runs;
    `--dry-run` prints `tier[<role>]: <tier> <flags>`.

### Launch paths (amendment 2026-11-25)

`orch.sh` applies `tiers.tsv` for the role tier and for escalation, unless that
command is already pinned. Interactive `cdamux worker spawn` uses
`[agents.cursor] command` and then the Cursor CLI picker; it does not read
`tiers.tsv` today. This decision does not add `cdamux worker spawn --model`.

Cursor rows (ids from `cursor-agent --list-models`, superseded by
[[ADR-024-failure-class-and-tiers|ADR-024]], then point 7 as amended 2026-12-23): small `composer-2.5`, medium
`grok-4.7-high-fast`, large `grok-4.7-xhigh`. No Claude Opus, Fable, or Sonnet on
those rows. A `--model` that lives only on the cdamux command freezes interactive
spawns and does not change the flags `orch.sh` takes from the TSV.

### Interactive spawns (amendment 2026-12-07)

Owner GO 2026-12-07 on the orch-token-workflow report (GO 3 of 7). Replaces the last
sentence of the 2026-11-25 amendment ("does not add `cdamux worker spawn --model`").

Interactive workers and orchestrators all ran on the one model of the configured
command, so a rebase-and-push cost the same as a review.

- **`--tier small|medium|large`** on `cdamux worker spawn` and `cdamux orch new` appends
  the client's flags from the tier table (point 7). cdamux embeds a copy
  (`cdamux/config/tiers.tsv`, kept identical by `test_agents.sh`); `ORCH_TIERS_FILE`
  replaces it, as for orch.sh. No row for that client and tier, or an unreadable table,
  refuses the spawn before any side effect.
- **`--model <id>`** is the escape hatch for a model outside the table. Claude
  Fable is the `xxl` row since 2026-12-11. The flag
  becomes `--model <id>` (`-m <id>` for opencode and codex). Plain ids only (it is typed
  into a shell). `--tier` and `--model` exclude each other. The orchestrator skill uses
  it only on the maintainer's explicit GO.
- **Explicit beats pinned**: unlike point 9 (orch.sh), a `--tier` / `--model` given at
  spawn **replaces** a `--model` / `-m` / `--effort` / `--variant` already on the
  configured command. Someone asked for it by name; a silent no-op would be worse.
  Without either flag the configured command runs as is (unchanged default; the host's
  default model is not touched by this decision).
- **Persistence**: the chosen flags are stored on the agent record (`launch_flags`) and
  reapplied by `restore` and `restart`, `--fresh` included (ADR-009), on resume and
  fresh commands alike. A restored worker keeps its tier.
- No escalation for interactive spawns: the orchestrator picks the tier per spec
  (`small` mechanical, `medium` writer and live operation, `large` reviewer, planner
  and research; `xxl` on the maintainer's word). Amended 2026-12-23 (#976): a live
  operation moved from `large` to `medium`, as the orchestrator skill already said.

### Grok Build argv0 (amendment 2026-12-08, background wait 2026-12-14)

`grok` is an argv0 of the Cursor family (Grok Build 2.x). Resolution treats it like
`agent` / `cursor-agent`: PATH fallback, parent `ps` / `CURSOR_INVOKED_AS`, the
`cursor` tier rows, and exec `-p --trust`. `grok` also gets
`--background-wait-timeout` (`ORCH_GROK_BG_WAIT`, default 3600). Grok's own 600 s
default exits the worker while a background verify is still running (#628).
`agent` and `cursor-agent` do not get that flag. Product client stays `cursor`; kit
`[agents.cursor] command` stays `cursor-agent`. Do not drop `agent` / `cursor-agent`.

### Escalation (#209)

Superseded 2026-12-11 by [[ADR-024-failure-class-and-tiers|ADR-024]]. The loop no
longer raises the tier on a failure. Point 13 still holds: a graph-plan task may
set `tier`, and that is where its worker starts.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep PATH order, document `ORCH_AGENT` | The reported bug: silent CLI switch from the launching session |
| Env markers only | Cursor/opencode markers are not documented; ancestry covers them |
| Guess a CLI for orch-auto from PATH | AFK picks a CLI nobody chose; a clear failure is cheaper |

## Consequences

- **Positive**: workers match the launching session; per-role overrides allow a
  cross-vendor second opinion (e.g. verifier on codex) without code changes.
- **Negative**: existing AFK env files without `ORCH_AGENT` now fail until it is set.
  A `node`-hosted CLI with no env marker and no recognisable script path falls back
  to `PATH`. Env markers are inherited, so they name the *outermost* marked CLI: a
  `cursor-agent` started under a Claude session (or in a tmux server first started
  from one) still sees `CLAUDECODE=1` and resolves `claude`; set `ORCH_AGENT` there.
  The parent is resolved at each agent call, so a run that outlives its launching
  session falls back to `PATH` for later roles.
- **Constraint**: never install a CLI ([[ADR-001-host-tools-vs-kit|ADR-001]]).
  Kit `[agents.cursor] command` stays `cursor-agent` (no `--model`). `--model` on
  that command is the pinned bypass for the process that executes it: interactive
  spawn stays on one model (no role tiers, no escalation) unless the spawn passes
  `--tier` / `--model` (amendment 2026-12-07). `orch.sh` does not read
  that command; it still picks small/medium/large from `tiers.tsv`.

## Amendments

- 2026-12-20 — [[ADR-030-agent-adapters|ADR-030]]: amends §2.4 and §7. The client candidates are the adapter registry (`adapter::get`, keyed by the persisted product name), which adds `factory`, `gemini` and the generic `acp`; the tier table (§7) is read through `AgentAdapter::tier_flags`, with `factory` and `gemini` rows and a fourth tier `xxl`. Existing rows are unchanged.
- 2026-12-20 — [[ADR-028-effect-based-worker-boundary|ADR-028]]: no CLI is refused for lack of a text guard; every client runs inside the cdamux sandbox (`--guard=sandbox`, the default).

## References

- [[../archive/plans/PLAN-207-worker-cli-inheritance|PLAN-207]], issue
  [#207](https://github.com/chatondearu/ai-dev-kit/issues/207)
- [[../archive/plans/PLAN-208-model-tiers|PLAN-208]], issue
  [#208](https://github.com/chatondearu/ai-dev-kit/issues/208)
- [[../archive/plans/PLAN-209-tier-escalation|PLAN-209]], issue
  [#209](https://github.com/chatondearu/ai-dev-kit/issues/209)
- `skills/core/cda-dev/scripts/lib/agents.sh`, `orch.sh`, `orch-auto.sh`,
  `skills/core/cda-dev/config/tiers.tsv`
- Operator docs: [`doc/orchestration.md`](../../doc/orchestration.md),
  [`doc/configuration.md`](../../doc/configuration.md)
