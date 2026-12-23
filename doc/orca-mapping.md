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
| Git worktrees per task | First-class UI + CLI | `cdamux run` and `cdamux worker spawn` worktrees |
| GitHub / Linear task UI | In-app | `gh` + Kanban skills; no in-app board |
| Multi-agent orchestration contract | Run / Task / Dispatch / inbox | `cdamux run` + event log, task graph, `cdamux msg` |
| Project memory (ADRs, PRDs) | Notes / generic | foam + `cda-foam` |
| CI-green PR pipeline | Operator workflow | `cdamux run` verify loop, frontier, review, `cdamux merge` |

## Orchestration model mapping

Orca’s supervised layer ([orchestration docs](https://www.onorca.dev/docs/cli/orchestration))
vs kit graph orchestration ([graph-orchestration.md](graph-orchestration.md), ADR-005).

| Orca concept | Role | CDA equivalent | Gap |
| ------------ | ---- | -------------- | --- |
| **Run** | Durable namespace + coordinator inbox | One `cdamux run`; `run_id` in the event log and `$CDAMUX_HOME/runs/<id>.json` | No `run-create` CLI |
| **Task** | Spec, deps, status lifecycle | `cdamux task` graph (issue tasks, `--graph-plan` tasks) | Statuses are cdamux's, not the Orca enum |
| **Dispatch** | One attempt; authority for completion | One worker worktree / one graph-plan task attempt | No `dispatchId`; retries are new agent hops of the run loop |
| **Message / Delivery** | FIFO inbox, `check --wait --ack` | `cdamux msg send\|read [--ack]` under `$CDAMUX_HOME/inbox/` (ADR-011 §4); idle nudge + turn-end digest hooks | No native `--wait` wake yet; Cursor `beforeSubmitPrompt` cannot inject |
| **worker_done** | Required completion with `taskId` + `dispatchId` | `.orch/worker-result.json` (convention); `run.end`; parent inbox `cdamux msg` done/error | No stale-dispatch guard; schema not enforced |
| **heartbeat** | Long-run liveness | `kind=report` every `ORCH_HEARTBEAT_SECS`, silence watchdog | — |
| **ask / decision gate** | Block task until coordinator answers | Grounding verifier and review gate; `cdamux msg` `ask` for interactive workers | No `gate-create` / `gate-resolve` API |
| **worker-start** | Supervised agent on worktree | `cdamux worker spawn` (interactive), `cdamux run` (headless) | Fleet visibility needs cdamux (ADR-001) |
| **Integrator** | Coordinator synthesis | None in `cdamux run`: one summary line per issue | Deliberate (dropped with the bash harness) |
| **Frontier / deps** | Task `blocked` until deps done | Issue body `Blocked by: #n` or `owner/repo#n`; `cdamux task frontier` | Same dependency idea, GitHub-native |

## Host / session mapping (Orca desktop ↔ cdamux)

| Orca capability | cdamux today | Kit touchpoint |
| --------------- | ------------ | -------------- |
| Worktree sidebar | Fleet tree + optional `cdamux worktree list` | `.orch/worktrees/` (runs only; not auto-linked — see `cdamux/docs/architecture.md`) |
| Terminal send | `cdamux send`, Fleet composer (`kind=answer` on pending ask) | — |
| Parallel agents | Multiple `cdamux spawn` sessions | `cdamux run --max-parallel` |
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
| New isolated branch + agent | `orca worktree create` / `worker-start --worktree new-child` | `cdamux run --issue N` or `cdamux worker spawn` |
| Supervised worker with completion | `orca orchestration worker-start` … `worker_done` | `cdamux run`: verify, review, CI, end notice |
| Wait for workers | `orca orchestration check --wait` | `cdamux proj progress` or the cdamux Graph tab |
| Multi-issue parallel + merge story | Run + tasks + workers | `cdamux run --issue A --issue B`, then `cdamux merge` |
| Intra-issue parallel (disjoint paths) | Multiple tasks / workers | `--graph-plan foam/plans/graph/….json` |
| DAG blocked on dependency | Task deps / gates | `Blocked by:` on issue body |
| Grounding vs plan/ADR | Coordinator review | `ORCH_GRAPH_VERIFY=1` |
| Cursor chat only, no harness | — | Parallel Tasks + `worker-result.schema.json` + integrator subagent ([graph-orchestration.md](graph-orchestration.md#without-cdamux)) |

## What we deliberately do not mirror

- Full ADE (embedded browser, design mode, VS Code-class editor).
- Orca dispatch IDs / decision gates beyond `ask`/`answer` (tmux-centric model; inbox is now on cdamux).
- Native iOS/Android app (tailnet web is the lightweight remote path).
- Linear UI (GitHub-first kit).
- Hosted Orca cloud VMs (operator-owned machines only).

## Suggested follow-ups

Shipped / in progress (visibility slice):

1. ~~Worker preamble~~ — `cda-dev/prompts/worker.md` + `cdamux/prompts/worker-preamble.md` (`cdamux msg`).
2. ~~cdamux schema errors (422) + stale badge~~ — `OrchGraphError` / `format_orch_graph_panel_ex`.

Shipped (P1 visibility):

6. Fleet worker rows from `$CDAMUX_HOME/agents/` + `$CDAMUX_HOME/runs/` (+ orch-only projects).
7. Project-level orch graph in TUI + `GET /v1/orch-graph?repo=` / `orch-status` / session `orch-graph`.
8. Run graph projected from the event log.

Shipped (P1.5 / P2 slice):

9. Fleet `o` + `#n` from `feat/<n>-*` / worktree; graph node detail + recent runs archive.
10. `@cdamux_state` hook override (`Done`/`Error` states).
11. `GET /v1/orch-runs?repo=` for archived finishes.
12. Interactive workers as tmux sessions linked by `@cdamux_*` options ([ADR-007](../foam/decisions/ADR-007-cdamux-session-hierarchy.md)).

Still deferred (full P2):

1. ~~Orca-style attention inbox with ack~~ — `cdamux msg` (+ idle nudge / turn-end digest); native `--wait` wake still deferred.
2. Per-node `started_at` timestamps in graph JSON.

## References

- [Orca — What is Orca?](https://www.onorca.dev/docs)
- [Orca — Orchestration CLI](https://www.onorca.dev/docs/cli/orchestration)
- [Orca — Supported agents](https://www.onorca.dev/docs/agents/supported)
- ADR-001 (host tools boundary), ADR-004 (cdamux), ADR-005 (graph orchestration)
- [`doc/graph-orchestration.md`](graph-orchestration.md), [`doc/orchestration.md`](orchestration.md)
