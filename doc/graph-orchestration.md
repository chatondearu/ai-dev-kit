# Graph orchestration (`cda-graph`)

Graph-first runs replace **one fat agent loop** with explicit nodes: one worker per
disjoint scope, short verify/fix motion, a grounding verifier. `cdamux run` writes the
task graph to the event log; see [run.md](../cdamux/docs/run.md) for the run and
[events.md](../cdamux/docs/events.md) for `cdamux task` and `cdamux proj`.

For comparison with **Orca** orchestration (Run / Task / Dispatch, `worker_done`), see
[Orca ↔ kit mapping](orca-mapping.md). Kit delivery is `cdamux msg`
([ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) §4).

## Quick start

```bash
# Several issues, one run lock; each issue ships its own PR
ORCH_GUARD=text cdamux run --repo /path/to/project --issue 12 --issue 15

# Intra-issue tasks: check the plan, then run it
cdamux run --issue 42 --graph-plan foam/plans/graph/issue-42.json --dry-run
ORCH_GUARD=text cdamux run --issue 42 --graph-plan foam/plans/graph/issue-42.json
```

`ORCH_GUARD=text` (Claude only) is needed today:
[agents of a run](../cdamux/docs/run.md#agents-of-a-run).

## Runtime artifacts

| Path | Content |
| ---- | ------- |
| `$CDAMUX_HOME/runs/<run_id>.json` | Cache of one run's graph: `session`, `pid`, `status`; `parent` = `$CDAMUX_AGENT_ID` for sub-runs. `cdamux proj rebuild` recreates it from the log |
| `$CDAMUX_HOME/agents/<id>.json` | One record per agent (`role=worker`, `phase`, links) |
| `pr` / `issue` on an Agent | `cdamux link <agent-id\|session>` detects them from the branch (`gh pr list --head`); `--pr` / `--issue` pin one, `--clear` drops both. No `gh` or offline: no link, no error |
| `.orch/worktrees/<N>-issue-<N>/.orch/agent-<phase>-<iter>.log` | Agent log of each hop of `run --issue N`, next to its verify and review logs |
| `.orch/run/` | `.steer` files and pr-fix logs |

Nodes and agents carry `cli`, `model`, `effort` and `tier`
([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)); cdamux shows
`[cli·tier]` on the Fleet worker row. Variables (`ORCH_GRAPH_VERIFY`,
`ORCH_SILENT_GRAPH_SECS`, …): [configuration.md](configuration.md#environment-variables).

Run agents are print mode, with no tmux session: follow them with
`cdamux proj progress`. Interactive sessions come from `cdamux orch new` and
`cdamux worker spawn`.

## Graph plan JSON

Store plans under `foam/plans/graph/`. Example:
[`graph-plan.example.json`](../skills/core/cda-graph/templates/graph-plan.example.json),
schema: [`graph-plan.schema.json`](../skills/core/cda-graph/templates/graph-plan.schema.json).

`--graph-plan` takes one `--issue`. The tasks are created as with
`cdamux task plan FILE --run <run_id>`, then run **one at a time** in `deps` order in the
issue worktree. A task may set `tier` (`small`, `medium`, `large`, `xxl`): its start
tier. It may set `paths`: a file changed outside them marks the task `blocked` with
`paths: <files>`. Then the issue gets review, PR and CI as usual
([flags](../cdamux/docs/run.md#flags)).

## Observability

| Surface | How |
| ------- | --- |
| **cdamux TUI** | Fleet → project or session → sidecar **Graph** (`p` pins, `g` full screen with the steps bar, `o` PR, `d` dismisses a finished run) |
| **CLI** | `cdamux proj tasks`, `cdamux proj progress`, `cdamux digest` |
| **cdamuxd web** | Tailnet dashboard → session → **Orch graph** |
| **API** | `GET /v1/sessions/{tmux-name}/orch-graph` · `GET /v1/orch-graph?repo=[&run=]` · `GET /v1/orch-status?repo=` · `GET /v1/orch-runs?repo=` |
| **Session hooks** | Opt-in `./install.sh --cdamux-hooks` writes agent status and injects an unread `cdamux msg` digest at turn end ([subagents.md](../cdamux/docs/subagents.md)) |

## Without cdamux

A human session can run the same pipeline by hand with host subagents: skill
[`cda-graph`](../skills/core/cda-graph/SKILL.md#cursor-session-fallback). That fallback
writes no run file; do not hand-write one.

Harness owner: `cda-dev`. ADRs:
[ADR-005](../foam/decisions/ADR-005-cda-graph-orchestration.md),
[ADR-029](../foam/decisions/ADR-029-task-graph.md).

## Headless single task

```bash
ORCH_GUARD=text cdamux run --mode headless --prompt "fix flaky test in pkg/foo" --max-iter 5
```

One agent and a verify loop in the current tree: no issue, worktree or PR.
