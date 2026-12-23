# Graph orchestration (`cda-graph`)

Graph-first runs replace **one fat agent loop** with explicit nodes: parallel
workers, short verify/fix motion, integrator fan-in, optional foam grounding.
OpenClaw Swarm uses the same idea (program orchestration, structured child output).

For comparison with **Orca** orchestration (Run / Task / Dispatch, `worker_done`), see
[Orca ↔ kit mapping](orca-mapping.md) — kit delivery is `cdamux msg` ([ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) §4), not Orca’s inbox API.

## Quick start

```bash
SKILL=~/.cursor/skills/cda-dev
REPO=/path/to/your/project

# Multi-issue pickup (integrator auto when 2+ issues)
bash "$SKILL/scripts/orch.sh" --repo "$REPO" --mode ready-pickup --issue 12 --issue 15

# Intra-issue tasks (validate plan first)
bash ~/.cursor/skills/cda-graph/scripts/graph-plan-validate.sh ./foam/plans/graph/issue-42.json
bash "$SKILL/scripts/orch.sh" --repo "$REPO" --mode ready-pickup --issue 42 \
  --graph-plan ./foam/plans/graph/issue-42.json
```

## Runtime artifact

| Path | Content |
| ---- | ------- |
| `$CDAMUX_HOME/runs/<run_id>.json` | Live DAG of one run via `cdamux state`: workers, implement/verify nodes, integrator; `session`, `pid`, `status` (`running` vs finished); `parent` = `$CDAMUX_AGENT_ID` for sub-runs ([ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) §5) |
| `$CDAMUX_HOME/agents/<id>.json` | One Agent per orch worker (`role=worker`, includes `phase` / `tmux_session`); silent no-op without `cdamux` |
| `pr` / `issue` on an Agent | PR and source issue (`{number,url,…}`): `orch.sh` records them when the worker's PR exists; `cdamux link <agent-id\|session>` detects them from the branch (`gh pr list --head`, cached 10 min as `links_checked_at`), `--pr N\|URL` / `--issue N` pin one (wins over detection), `--clear` drops both. No `gh` or offline: no link, no error |
| `.orch/run/<id>.json` | Per-worker progress artefact (TTY dashboard); not the Fleet source of truth |
| `.orch/integrator-report.md` | Human-readable synthesis after multi-worker runs |

Nodes of an agent run (implement / fix, verifier, integrator) carry `cli`, `model`,
`effort` and `tier` ([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)).
The same four optional fields sit on each worker Agent; cdamux shows `[cli·tier]` on the
Fleet worker row and `model` / `effort` in the worker sidecar.

## Environment variables

| Variable | Default | Meaning |
| -------- | ------- | ------- |
| `ORCH_GRAPH` | `1` | Write the live graph; `0` / `--no-graph` disables |
| `ORCH_GRAPH_VERIFY` | `1` | Verifier agent after local verify (plan/ADR grounding); `0` disables (ADR-006) |
| `ORCH_GRAPH_INTEGRATOR` | `auto` | `auto` = integrator when 2+ issues; `1` = always; `0` = never |
| `ORCH_GRAPH_PLAN_PARALLEL` | `auto` | `auto` = parallel tasks when paths disjoint; `parallel` = require disjoint; `sequential` = always serial |
| `ORCH_GRAPH_PLAN_MAX_PARALLEL` | `$ORCH_MAX_PARALLEL` | Cap parallel graph-plan tasks (default 3) |
| `ORCH_TMUX` | `1` | `1` = each worker's agent runs in a tmux session `orch-<run>-<worker>` (see below); set `0` for headless tests; ignored with `--sandbox` |
| `ORCH_TMUX_KEEP` | `0` | `1` = keep the worker session after the agent exits (`@cdamux_state` `done` / `error`) |

### Workers in tmux (`ORCH_TMUX=1`)

Default on ([ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) §1). Each
worker's agent runs in a detached tmux session so cdamux can preview its pane and you
can attach with `tmux attach -t orch-<run>-<worker>`. Options set on the session:
`@cdamux_run` (`ORCH_RUN_ID`), `@cdamux_role=worker`, `@cdamux_agent`, `@cdamux_state`
(mirrors the phase: `pending` → `idle`), and `@cdamux_parent` when orch itself runs
inside tmux (the worker then nests under that session in Fleet). Worker Agents gain
`tmux_session` and `log` (`.orch/run/<worker>.log`, used as preview once the session
is gone). The session is killed when the agent exits unless `ORCH_TMUX_KEEP=1`; Ctrl-C
kills the run's sessions. `--sandbox` forces headless because the tmux server runs
outside bubblewrap. Decision: [ADR-007](../foam/decisions/ADR-007-cdamux-session-hierarchy.md).

`cdamux orch new` (skill `cda-orchestrator`) starts the interactive parent session.
Interactive `cdamux worker spawn|ls|peek` (needs `$CDAMUX_AGENT_ID`) is separate from
harness `ORCH_TMUX=1`: the CLI spawns human-driven panes under the caller's
orchestrator. Ready-pickup workers are published through `cdamux state` (run, nodes,
one Agent per worker); with `$CDAMUX_AGENT_ID` set the orch run is a sub-run of that
agent, and orch emits parent `cdamux msg` on each worker `done`/`blocked`/`error` plus
one run-end message (`ref` = `.orch/integrator-report.md`). While that run is
still going, print-mode `orch.sh` also sends a `kind=report` heartbeat every
`ORCH_HEARTBEAT_SECS` (default 300): `phase`, `age`, and `issues`. Without `cdamux` on
`PATH`, state and msg writes no-op (no Fleet visibility; ADR-001).

While the phase is `graph implement` or `graph fix`, the loop watches the worker
log and the tmux pane beside the agent. No new bytes for `ORCH_SILENT_GRAPH_SECS`
(default 900, see [configuration](configuration.md)) sends one parent `kind=report`,
marks the issue `blocked`, and does not start another fix hop. A growing log or
pane resets that clock. Verify and CI are not watched. This is not the 15-minute
reminder for a worker that is already `blocked`
([ADR-020](../foam/decisions/ADR-020-orch-run-liveness.md)).

## Graph plan JSON

Store plans under `foam/plans/graph/` or `.orch/graph/` (gitignored). Example:
[`skills/core/cda-graph/templates/graph-plan.example.json`](../skills/core/cda-graph/templates/graph-plan.example.json).

Each task may set `tier` (`small`, `medium`, `large`, `xxl`): the tier its worker runs at
([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)). The task tier
is kept for the one same-tier quality retry; the worker never climbs a tier on failure
([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)). Unset → the role default.

**Parallel safety:** tasks must not share overlapping `paths` prefixes. Validate:

```bash
bash ~/.cursor/skills/cda-graph/scripts/graph-plan-validate.sh my-plan.json
```

**Paths are enforced:** after a task's worker returns, any changed file outside its `paths` (and outside `.orch/`) sets the task to `blocked` with reason `paths: <files>`; tasks without `paths` are unrestricted.

## Observability

| Surface | How |
| ------- | --- |
| **cdamux TUI** | Fleet → select **project** or session → sidecar **Graph** (focus graph of the selected row, `p` pins it); a live run nests under a session only when that session's `@cdamux_run` claims it and the run's `session` field matches (unclaimed / headless / post-kill orphans sit under the project — #335); workers (`⚙ #id` from `$CDAMUX_HOME/agents` with the same `run`) and worker sessions nest under the run; `d` dismisses a finished/orphan run or worker (finalize + archive; dormant kept; confirm when multi-entity — #336); a session sidecar/Graph shows `@cdamux_run` only, a project the latest; `g` opens the same graph full screen (`h j k l` along edges, `Enter` session, `e` card, `o` PR) with a steps bar (implement / verify / review / CI / PR) for the selected worker |
| **cdamux sessions** | `ORCH_TMUX=1` harness workers and interactive `cdamux worker spawn` panes are tmux sessions linked by `@cdamux_parent` / `@cdamux_run` / `@cdamux_role`; CLI sub-agents show as child rows (`cdamux/docs/subagents.md`, hooks via `./install.sh --cdamux-hooks`) |
| **cdamuxd web** | Tailnet dashboard → session → **Orch graph** (canvas, polls API) |
| **API** | `GET /v1/sessions/{tmux-name}/orch-graph` |
| **API (project)** | `GET /v1/orch-graph?repo=[&run=]` (default: latest run under `$CDAMUX_HOME/runs/`) · `GET /v1/orch-status?repo=` (workers from agents) · `GET /v1/orch-runs?repo=` (live then finished; `live` flag) |
| **Session hooks** | Opt-in `./install.sh --cdamux-hooks` writes agent status to `$CDAMUX_HOME/agents/<id>.json` via `cdamux state append` (Fleet prefers that) and injects an unread `cdamux msg` digest on turn-end (Claude `Stop` / Cursor `stop.followup_message`). Cursor `beforeSubmitPrompt` cannot inject context. Transitional `@cdamux_state` (set by `ORCH_TMUX=1`) remains a fallback before pane heuristics — see `cdamux/docs/subagents.md` |
| **PR / issue links** | Fleet rows show the cached links of the agent (`PR#12`, `#7`, PR colour = state) and the Preview chrome box reads `PR #12 OPEN · issue #7` + the PR title; the labels are OSC 8 hyperlinks when the URL is known (tmux: see `cdamux/docs/dogfood.md`). `o` opens the PR, else the issue (cached link, else branch `feat/<n>-*` or numeric worker id) with `gh pr\|issue view N --web`, falling back to the OS opener on the URL. Read-only: detection stays in `cdamux link` / `orch.sh` |

## Cursor-only (no harness)

**Do not invent** graph files by hand — cdamux requires `run_id` +
`nodes`/`edges` ([orch-graph.schema.json](../skills/core/cda-graph/templates/orch-graph.schema.json)).

```bash
G=~/.cursor/skills/cda-graph/scripts/graph-node.sh
bash "$G" init --repo "$REPO"          # prints $CDAMUX_HOME/runs/<run_id>.json
# update nodes as Tasks run; then:
bash "$G" finish --outcome ok
```

`init` always starts a new run. `node` / `edge` / `finish` write to `--run-id ID`,
else `$ORCH_RUN_ID` (set inside orch workers), else the newest running run created from
the current tmux session; otherwise they fail. Requires `cdamux` on `PATH`.

1. Split plan into disjoint file scopes; `graph-node.sh init`.
2. Dispatch parallel subagents (one scope each); each returns JSON like `worker-result.schema.json` and updates a graph node.
3. Integrator subagent reads summaries → one review (`cda-review`) on combined diff; `graph-node.sh finish`.

Skill: `cda-graph`. Harness owner: `cda-dev`. ADR: [ADR-005](../foam/decisions/ADR-005-cda-graph-orchestration.md).

## Headless single task

`headless.sh` uses the same graph motion nodes (`implement` / `verify` / `fix`) when
`ORCH_GRAPH=1` (default):

```bash
bash "$SKILL/scripts/headless.sh" --prompt "fix flaky test in pkg/foo" --max-iter 5
```
