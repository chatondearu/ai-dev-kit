---
name: cda-graph
description: >-
  Reference for `cdamux run` graph features: intra-issue tasks (--graph-plan),
  the foam-grounded verifier, the task graph (`cdamux proj tasks`) and the live run
  JSON ($CDAMUX_HOME/runs/<run_id>.json). Use when writing or validating a graph plan,
  reading a run's graph, or debugging a verifier step. To run issues,
  use cda-dev; to drive interactive workers, use cda-orchestrator.
---

# CDA graph orchestration

If `CDAMUX_AGENT_ID` is unset, no orchestrator launched this session: the person in this chat is the parent, reply here, and send no `cdamux msg`. If it is set, that orchestrator is the parent: send `done` there, or `error` when blocked.

Operator reference: [doc/graph-orchestration.md](../../../doc/graph-orchestration.md).

## Mental model (OpenClaw-aligned)

| Layer | Role |
| ----- | ---- |
| **Motion** | Short bounded nodes: implement → verify → (optional) fix, same tier |
| **Structure** | DAG: issues `Blocked by:`, plan tasks, foam ADRs |
| **Fan-out** | One worker per disjoint scope (issue or `--graph-plan` task) |
| **Fan-in** | One `summary #N done\|blocked` line per issue (`cdamux run` runs no integrator agent) |
| **Grounding** | Verifier node checks plan/ADR (on by default) |

Loops are for **convergence** (one PR, CI, TDD) — not for carrying a whole epic in one chat.

## Cookbook

`ORCH_GUARD=text` (Claude only) is needed today: run agents cannot use the default sandbox
guard yet ([run.md](../../../cdamux/docs/run.md#agents-of-a-run)).

### 1 — Multi-issue ready pickup

```bash
ORCH_GUARD=text cdamux run --repo /path/to/project --issue 12 --issue 15
# → task graph in the event log (`cdamux proj tasks`), cached in $CDAMUX_HOME/runs/<run_id>.json
```

### 2 — Grounding verifier (foam / plan)

```bash
ORCH_GUARD=text cdamux run --issue 12                       # verifier on by default
ORCH_GUARD=text ORCH_GRAPH_VERIFY=0 cdamux run --issue 12   # off
```

The verifier creates `.orch/verifier-ok` or `.orch/verifier-fail` in the worktree.

### 3 — Intra-issue graph plan

```bash
# Copy and edit:
cp ~/.cursor/skills/cda-graph/templates/graph-plan.example.json foam/plans/graph/PLAN-42-tasks.json

bash ~/.cursor/skills/cda-graph/scripts/graph-plan-validate.sh foam/plans/graph/PLAN-42-tasks.json

# One --issue only; tasks run one at a time, in `deps` order:
ORCH_GUARD=text cdamux run --issue 42 --graph-plan foam/plans/graph/PLAN-42-tasks.json
```

Each task writes `.orch/task-<id>-result.json` in the shared worktree.

`paths` is enforced: a file changed outside a task's `paths` marks that task `blocked` with reason `paths: <files>`.

A task may list `deps` (ids of other tasks of the plan). `cdamux run --graph-plan` writes the tasks and their `depends` edges to the event log ([ADR-029](../../../foam/decisions/ADR-029-task-graph.md)), as `cdamux task plan FILE --run <run_id>` does alone, then runs them in `deps` order; an unknown dep or a cycle is refused. `cdamux proj tasks` shows what is blocked.

### 4 — Watch the graph

- **cdamux** TUI: Fleet → **project** or session → sidecar **Graph** (focus graph, `p` pins); expand project for `⚙` worker Agents under `$CDAMUX_HOME/agents/`; `o` opens GitHub issue from `feat/<n>-*`; `g` = the graph full screen + steps bar of the selected worker (`G` cycles `group_by`)
- `cdamux run` workers are print mode, with no tmux session: follow them with `cdamux proj progress`. CLI sub-agents appear as child rows when `./install.sh --cdamux-hooks` is on ([ADR-007](../../../foam/decisions/ADR-007-cdamux-session-hierarchy.md))
- Hooks: `tmux set-option -t SESSION @cdamux_state running|waiting|done|error` (Fleet prefers over pane heuristics)
- One run file per id: `$CDAMUX_HOME/runs/<run_id>.json` (`session`, `pid`); Fleet / API read that tree (no in-repo `.orch/graph` writers)
- Finish: the run's end sets `status` / `ended_at` on the same run file (shown as recent runs when not live); `cdamux proj rebuild` recreates missing files from the log
- **API**: `GET /v1/orch-graph?repo=` · `GET /v1/orch-status?repo=` · `GET /v1/orch-runs?repo=`

## Harness flags (summary)

| Flag / env | Effect |
| ---------- | ------ |
| `ORCH_GRAPH_VERIFY=0` | No verifier agent (default: it runs on the open PR) |
| `--graph-plan FILE` | Intra-issue tasks, one at a time; a task may set `tier` (`small\|medium\|large\|xxl`) as its start tier |
| `ORCH_TIER` | Parent-chosen tier for this run. Infra stops. Quality retries once at this tier (effort one step up), then the run is blocked. The loop does not climb. The reviewer runs at `large` at least whatever this says; the verifier never runs below the writer's tier ([ADR-024](../../../foam/decisions/ADR-024-failure-class-and-tiers.md)) |

## JSON schemas

| File | Purpose |
| ---- | ------- |
| [templates/graph-plan.schema.json](templates/graph-plan.schema.json) | `--graph-plan` |
| [templates/orch-graph.schema.json](templates/orch-graph.schema.json) | `$CDAMUX_HOME/runs/<run_id>.json` |
| [../cda-dev/templates/worker-result.schema.json](../cda-dev/templates/worker-result.schema.json) | Worker / task output |

## Cursor session fallback

A cdamux orchestrator does not run this fallback. It dispatches `cdamux run` in the background and ends the turn.
Without `cdamux` (or when no agent CLI is available), a human session runs the **same pipeline**
as `cda-dev` via host Task/subagents or manual steps: provision worktrees,
dispatch workers, verify, systematic review, open/update PRs, and CI watch.
Use `cda-dev` prompts, ledger template, and hard rules — master never edits
product source; do not merge or invent product decisions.

**Do not hand-write** graph files. Use `graph-node.sh` (same
`init`/`node`/`edge`/`finish`; publishes via `cdamux state` under `$CDAMUX_HOME`). `init` starts
a new run and prints its file; `node` / `edge` / `finish` target `--run-id`, else
`$ORCH_RUN_ID`, else the newest live run of the current tmux session (outside tmux,
pass `--run-id <basename of the init output>`):

```bash
G=~/.cursor/skills/cda-graph/scripts/graph-node.sh
bash "$G" init --repo .
bash "$G" node --id integrator --kind integrator --phase pending --status queued --message "awaiting tasks"
# one node per parallel Task (disjoint scopes):
bash "$G" node --id task-api --kind worker --phase implement --status running --message "API" --parent integrator
# … after each Task finishes:
bash "$G" node --id task-api --kind worker --phase done --status done --message "ok" --parent integrator
bash "$G" finish --outcome ok
```

Steps:

1. `graph-node.sh init`, provision worktrees, then dispatch parallel Task
   subagents (one disjoint scope / worktree each).
2. Each Task implements in its worktree, runs verify, writes
   `.orch/worker-result.json` / task result JSON per
   [worker-result.schema.json](../cda-dev/templates/worker-result.schema.json),
   and updates its graph node via `graph-node.sh node`.
3. One integrator subagent + `cda-review` on the combined diff; then
   `graph-node.sh finish`.
4. Open/update PRs and watch CI (`gh pr checks --watch`) until green; do not
   merge.

## References

- Skill `cda-dev` — harness owner
- ADR [[ADR-005-cda-graph-orchestration|ADR-005]]
- Orca crosswalk: [doc/orca-mapping.md](../../../doc/orca-mapping.md)
- [foam/graph/README.md](../../../foam/graph/README.md)
- OpenClaw Swarm: program = orchestration (`Promise.all`, structured child results)
