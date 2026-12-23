# Architecture — agent orchestration

## Components

| Piece | Role |
| ----- | ---- |
| `cda-triage` | Turns inbound issues into Ready + durable **agent brief** (or needs-info / human) |
| `cdamux run` | One issue (or `pr-fix`) from worktree to PR: verify loop, grounding verifier, review, CI watch ([run.md](../cdamux/docs/run.md)). `run gate-batch` runs one `verify-gate` on `integration/<run_id>` and does not merge |
| `cdamux merge` | The one command that writes the default branch ([merge.md](../cdamux/docs/merge.md)) |
| `cdamux task`, `cdamux log` | Task graph and the event log it is folded from ([events.md](../cdamux/docs/events.md)) |
| `cdamux orch new` + `cda-orchestrator` | Interactive long-lived orchestrator tmux host (skill-driven spawn/msg) — see [orchestration.md](orchestration.md), [cdamux/docs/architecture.md](../cdamux/docs/architecture.md) |
| `cda-graph` | Graph plans and the run graph (see [graph-orchestration.md](graph-orchestration.md)) |
| `cdamux run --watch` | Opt-in tick: claim Ready cards and run them |
| `cdamux run --mode headless` | One prompt + verify in the current tree — **no** issue / worktree / PR |
| Host agent CLI | `agent` / `cursor-agent` / `grok` / `claude` / `opencode` / `codex` / `agy`: the launching session's CLI, `ORCH_AGENT` / `ORCH_AGENT_<ROLE>` overrides (ADR-010) |

Boundary (accepted ADRs):

- **ADR-001** — Host apps stay outside the kit; headless ≠ Kanban.
- **ADR-002** — Fast lane and unattended Ready pickup; headless stays one prompt, no issue or PR.
- **ADR-016** — Only a meta PR is merged without a human, by `cdamux merge`.

## Ready → PR flow

```mermaid
flowchart TD
  issue[GitHub_issue] --> triage[cda_triage]
  triage -->|agent_brief| ready[Board_Ready]
  triage -->|multi_PR_or_architecture| prd[PRD_plus_PLAN]
  prd --> ready
  ready --> auto[run_watch_optional]
  ready --> run[cdamux_run]
  auto --> run
  run --> lane{PLAN_file?}
  lane -->|yes| full[LANE_full]
  lane -->|no| fast[LANE_fast_brief]
  full --> pr[PR_CI_green]
  fast --> pr
  pr --> human[Human_merge]
```

For code, autonomy stops at a **mergeable, CI-green PR**. A meta PR (ADR-016
allowlist) is merged by the run.

## Lanes

| Condition | Lane | Contract |
| --------- | ---- | -------- |
| `foam/plans/PLAN-<id>-*.md` exists ([ADR-025](../foam/decisions/ADR-025-foam-holds-prd-and-plans.md)), or the `ready` card links a plan (`[[../plans/PLAN-<epic#>-slug]]`) | `full` | Plan (+ epic PRD from `foam/prd/` when present) |
| No plan; `OWNER`/`MEMBER`/`COLLABORATOR` comment contains `## Agent Brief` | `fast` | Agent brief only |
| No plan, no trusted comment; foam card is `ready` and has `## Acceptance` or `## Done when` | `fast` | The card (read from the base commit, not the working tree; the only source for a slug id, which never calls `gh`) |
| No plan and no brief | — | Run refused |

Single-PR work: a card with `## Goal` and `## Acceptance` (or `## Done when`) is the
contract; PRD + plan only for multi-PR work or an architecture decision.
`doc-hygiene.sh --check` fails a `ready` card without that section and warns on a plan
with a single slice.

## Graph motion (one issue)

```mermaid
flowchart LR
  I[implement] --> V[verify]
  V -->|fail, once| F[fix] --> V
  V -->|green| PR[open PR]
  PR --> G[grounding verifier]
  G --> R[review by diff class]
  R --> CI[CI watch]
  CI -->|meta PR| M[cdamux merge]
  CI -->|code PR| H[in-review]
```

A maintainer merge mid-run ends the run `done` (no further pushes). Each issue of a
multi-issue run follows this loop on its own. Details:
[run.md](../cdamux/docs/run.md#the-loop), [graph-orchestration.md](graph-orchestration.md).

## What headless is for

Local one-shot tasks (“fix this test”) with `cdamux run --mode headless`. It does
**not** claim board cards or open PRs. Use `cdamux run` for ticket-backed work.
