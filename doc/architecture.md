# Architecture — agent orchestration

## Components

| Piece | Role |
| ----- | ---- |
| `cda-triage` | Turns inbound issues into Ready + durable **agent brief** (or needs-info / human) |
| `orch.sh` | Kanban modes: intake, **ready-pickup**, pr-fix — worktrees, graph motion nodes, PR, CI watch. `--gate-batch` runs one `verify-gate` on `integration/<run_id>` and does not merge |
| `cdamux orch new` + `cda-orchestrator` | Interactive long-lived orchestrator tmux host (skill-driven spawn/msg); distinct from `orch.sh` — see [graph-orchestration.md](graph-orchestration.md), [cdamux/docs/architecture.md](../cdamux/docs/architecture.md) |
| `cda-graph` | Model + foam export; live `$CDAMUX_HOME/runs/<run_id>.json` (see [graph-orchestration.md](graph-orchestration.md)) |
| `orch-auto.sh` | Opt-in poller: discover Ready → call `ready-pickup` |
| `headless.sh` | One prompt + verify in the current tree — **no** issue / worktree / PR |
| Host agent CLI | `agent` / `cursor-agent` / `grok` / `claude` / `opencode` / `codex` / `agy`: the launching session's CLI, `ORCH_AGENT` / `ORCH_AGENT_<ROLE>` overrides (ADR-010) |

Boundary (accepted ADRs):

- **ADR-001** — Host apps stay outside the kit; headless ≠ Kanban.
- **ADR-002** — Fast-lane + orch-auto; do not teach headless `--issue` / open PR.

## Ready → PR flow

```mermaid
flowchart TD
  issue[GitHub_issue] --> triage[cda_triage]
  triage -->|agent_brief| ready[Board_Ready]
  triage -->|multi_PR_or_architecture| prd[PRD_plus_PLAN]
  prd --> ready
  ready --> auto[orch_auto_optional]
  ready --> orch[orch_ready_pickup]
  auto --> orch
  orch --> lane{PLAN_file?}
  lane -->|yes| full[LANE_full]
  lane -->|no| fast[LANE_fast_brief]
  full --> pr[PR_CI_green]
  fast --> pr
  pr --> human[Human_merge]
```

Autonomy stops at a **mergeable, CI-green PR**. No auto-merge.

## Lanes (`ready-pickup`)

| Condition | Lane | Contract |
| --------- | ---- | -------- |
| `foam/plans/PLAN-<id>-*.md` exists ([ADR-025](../foam/decisions/ADR-025-foam-holds-prd-and-plans.md)), or the `ready` card links a plan (`[[../plans/PLAN-<epic#>-slug]]`) | `full` | Plan (+ epic PRD from `foam/prd/` when present) |
| No plan; `OWNER`/`MEMBER`/`COLLABORATOR` comment contains `## Agent Brief` | `fast` | Agent brief only |
| No plan, no trusted comment; foam card is `ready` and has `## Acceptance` or `## Done when` | `fast` | The card (read from the worker worktree cut at `ORCH_BASE`; the only source for a slug id, which never calls `gh`) |
| No plan and no brief | — | Worker blocked |

Single-PR work: a card with `## Goal` and `## Acceptance` (or `## Done when`) is the
contract; PRD + plan only for multi-PR work or an architecture decision.
`doc-hygiene.sh --check` fails a `ready` card without that section and warns on a plan
with a single slice.

## Graph motion (ready-pickup)

```mermaid
flowchart LR
  subgraph workers [Fan-out]
    W1[worker issue A]
    W2[worker issue B]
  end
  subgraph nodes [Per worker]
    I[implement]
    V[verify]
    F[fix optional]
  end
  W1 -->|MERGED before iter| D[done merged by maintainer]
  W1 --> I --> V
  V -->|fail| F --> I
  W2 --> I
  W1 --> INT[integrator]
  W2 --> INT
  INT --> PR[PR plus CI]
  PR -->|MERGED before review| D
```

A maintainer merge mid-run short-circuits the worker to `done` (no further
pushes). Missing PR after a green loop gets one bounded open-PR step before
`blocked`. Multi-issue runs write `$CDAMUX_HOME/runs/<run_id>.json` via
`cdamux state`. Intra-issue fan-out uses `--graph-plan` (parallel when task
`paths` are disjoint). Details: [graph-orchestration.md](graph-orchestration.md).

## What headless is for

Local one-shot tasks (“fix this test”) with graph motion nodes when `ORCH_GRAPH=1`.
It does **not** claim board cards or open PRs. Use orch / orch-auto for ticket-backed work.
