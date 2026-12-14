# Orca ↔ CDA kit mapping

Cross-reference between [Orca](https://www.onorca.dev/) (Agent Development Environment,
[stablyai/orca](https://github.com/stablyai/orca)) and this repository: **kit**
(`cda-dev`, `cda-graph`, `cda-kanban`, foam) plus **cdamux** (tmux host tool, ADR-004).

Orca is **not** a dependency of the kit (ADR-001). This page is for operators comparing
tools and planning incremental parity where it pays off.

**Competitor matrix (cdamux UX):** [`cdamux/docs/research.md`](../cdamux/docs/research.md#orca-onorcadev).

## Product split (who owns what)

| Concern | Orca | CDA |
| ------- | ---- | --- |
| Desktop shell (editor, GPU terminal, browser) | Native app | tmux + cdamux TUI / tailnet web |
| Git worktrees per task | First-class UI + CLI | `orch.sh` worktrees; cdamux optional spawn |
| GitHub / Linear task UI | In-app | `gh` + Kanban skills; no in-app board |
| Multi-agent orchestration contract | Run / Task / Dispatch / inbox | `orch.sh` + `$CDAMUX_HOME/runs/` via `cdamux state` (hard cut #252; silent no-op without cdamux) |
| Project memory (ADRs, PRDs) | Notes / generic | foam + `cda-foam` |
| CI-green PR pipeline | Operator workflow | `cda-dev` verify loop, frontier, integrator |

## Orchestration model mapping

Orca’s supervised layer ([orchestration docs](https://www.onorca.dev/docs/cli/orchestration))
vs kit graph orchestration ([graph-orchestration.md](graph-orchestration.md), ADR-005).

| Orca concept | Role | CDA equivalent | Gap |
| ------------ | ---- | -------------- | --- |
| **Run** | Durable namespace + coordinator inbox | One `orch.sh` invocation; `run_id` in `$CDAMUX_HOME/runs/<id>.json` | No persistent inbox across runs; no `run-create` CLI |
| **Task** | Spec, deps, status lifecycle | GitHub issue + optional `foam/plans/graph/*.json` tasks | Status not stored as Orca enum; use issue state + worker Agents under `$CDAMUX_HOME/agents/` |
| **Dispatch** | One attempt; authority for completion | One worker worktree / one graph-plan task attempt | No `dispatchId`; retries are new agent iterations inside `orch_graph_worker` |
| **Message / Delivery** | FIFO inbox, `check --wait --ack` | `cdamux msg send\|read [--ack]` under `$CDAMUX_HOME/inbox/` (ADR-011 §4); idle nudge + turn-end digest hooks | No native `--wait` wake yet; Cursor `beforeSubmitPrompt` cannot inject |
| **worker_done** | Required completion with `taskId` + `dispatchId` | `.orch/worker-result.json` (convention); `.orch/run/<id>.rc`; parent inbox `cdamux msg` on done/blocked/error + run end (#253) | No stale-dispatch guard; schema not enforced in harness |
| **heartbeat** | Long-run liveness | None | Optional future: `.orch/run/<id>.heartbeat` |
| **ask / decision gate** | Block task until coordinator answers | `ORCH_GRAPH_VERIFY` verifier; human in chat | No `gate-create` / `gate-resolve` API |
| **worker-start** | Supervised agent on worktree | `cdamux worker spawn` (interactive) + `orch_ready_pickup_one`; `orch.sh` publishes run/nodes/Agents via `cdamux state` only (no-op without binary) | Fleet visibility needs cdamux (ADR-001) |
| **Integrator** | Coordinator synthesis | `orch_graph_integrator_run` (2+ issues or graph-plan) | Same idea; different trigger rules |
| **Frontier / deps** | Task `blocked` until deps done | Issue body `Blocked by: #n` or `owner/repo#n` + `orch_frontier_partition` | Same dependency idea, GitHub-native |

## Host / session mapping (Orca desktop ↔ cdamux)

| Orca capability | cdamux today | Kit touchpoint |
| --------------- | ------------ | -------------- |
| Worktree sidebar | Fleet tree + optional `cdamux worktree list` | `.orch/worktrees/` (orch only; not auto-linked — see `cdamux/docs/architecture.md`) |
| Terminal send | `cdamux send`, Fleet composer (`kind=answer` on pending ask) | — |
| Parallel agents | Multiple `cdamux spawn` sessions | `orch.sh --max-parallel` |
| Preview / status | Pane capture, idle / needs_input | — |
| Diff review → agent | `cdamux review` (hunks) | `cda-review` on PR |
| Inline diff line comments | Rich diff UI | Hunk-based review only |
| Orch graph view | Sidecar + `GET …/orch-graph` | Reads `$CDAMUX_HOME/runs/` (+ Agents); session endpoint binds only via `@cdamux_run` (#335) |
| SSH remote worktrees | Tailnet API (read/send); Mosh doc | No remote file/git IDE |
| Mobile app | Web UI on tailnet (partial) | — |
| GitHub / Linear in-app | — | `cda-kanban`, `gh-board.sh` |
| Usage / account tracking | — | BYO subscriptions; no metering |
| `orca status --json` for agents | `cdamuxd` health + sessions API | No single “drive cdamux” skill shipped |
| Multi-repo parent folder chat | — | Multi-root discover in cdamux config |

## Command / workflow cheatsheet

Rough “same intent” paths (Orca → CDA). Orca commands require the Orca app + experimental orchestration where noted.

| Intent | Orca (reference) | CDA |
| ------ | ---------------- | --- |
| One-shot prompt in existing pane | `orca terminal send` | `cdamux send <session> "…"` |
| New isolated branch + agent | `orca worktree create` / `worker-start --worktree new-child` | `orch.sh --mode ready-pickup --issue N` or spawn modal + git worktree |
| Supervised worker with completion | `orca orchestration worker-start` … `worker_done` | Worker prompt + `worker-result.json`; graph nodes in `$CDAMUX_HOME/runs/` |
| Wait for workers | `orca orchestration check --wait` | Poll `.orch/run/*.rc` or watch cdamux Orch graph (`$CDAMUX_HOME/runs/`) |
| Multi-issue parallel + merge story | Run + tasks + workers | `orch.sh --issue A --issue B` → integrator |
| Intra-issue parallel (disjoint paths) | Multiple tasks / workers | `--graph-plan foam/plans/graph/….json` |
| DAG blocked on dependency | Task deps / gates | `Blocked by:` on issue body |
| Grounding vs plan/ADR | Coordinator review | `ORCH_GRAPH_VERIFY=1` |
| Disable live graph file | — | `ORCH_GRAPH=0` / `--no-graph` |
| Cursor chat only, no harness | — | `graph-node.sh` + parallel Tasks + `worker-result.schema.json` + integrator ([graph-orchestration.md](graph-orchestration.md)) |

## What we deliberately do not mirror

- Full ADE (embedded browser, design mode, VS Code-class editor).
- Orca dispatch IDs / decision gates beyond `ask`/`answer` (tmux-centric model; inbox is now on cdamux).
- Native iOS/Android app (tailnet web is the lightweight remote path).
- Linear UI (GitHub-first kit).
- Hosted Orca cloud VMs (operator-owned machines only).

## Suggested follow-ups

Shipped / in progress (visibility slice):

1. ~~Warn on `worker-result.json` in `orch.sh`~~ — `orch_worker_result_warn`.
2. ~~Worker preamble~~ — `cda-dev/prompts/worker.md` + `cdamux/prompts/worker-preamble.md` (`cdamux msg`).
3. ~~`graph-node.sh` + schema for Cursor fallback~~ — avoids hand-written invalid graphs.
4. ~~cdamux schema errors (422) + stale badge~~ — `OrchGraphError` / `format_orch_graph_panel_ex`.
5. ~~bash `export -f` for graph helpers~~ — workers actually write nodes under `bash -c`.

Shipped (P1 visibility):

6. Fleet worker rows from `$CDAMUX_HOME/agents/` + `$CDAMUX_HOME/runs/` (+ orch-only projects).
7. Project-level orch graph in TUI + `GET /v1/orch-graph?repo=` / `orch-status` / session `orch-graph`.
8. Atomic graph writes (`flock` + `cdamux state`) + sandbox bind of `ORCH_REPO/.orch` artefacts.

Shipped (P1.5 / P2 slice):

9. Fleet `o` + `#n` from `feat/<n>-*` / worktree; graph node detail + recent runs archive.
10. `@cdamux_state` hook override (`Done`/`Error` states).
11. `GET /v1/orch-runs?repo=` for archived finishes.
12. `ORCH_TMUX=1` workers as tmux sessions linked by `@cdamux_*` options ([ADR-007](../foam/decisions/ADR-007-cdamux-session-hierarchy.md)).

Still deferred (full P2):

1. ~~Orca-style attention inbox with ack~~ — `cdamux msg` (+ idle nudge / turn-end digest); native `--wait` wake still deferred.
2. Per-node `started_at` timestamps in graph JSON.

## References

- [Orca — What is Orca?](https://www.onorca.dev/docs)
- [Orca — Orchestration CLI](https://www.onorca.dev/docs/cli/orchestration)
- [Orca — Supported agents](https://www.onorca.dev/docs/agents/supported)
- ADR-001 (host tools boundary), ADR-004 (cdamux), ADR-005 (graph orchestration)
- [`doc/graph-orchestration.md`](graph-orchestration.md), [`doc/orchestration.md`](orchestration.md)
