---
name: cda-plan
description: >-
  Create or update implementation plans under foam/plans/ from an approved PRD and
  GitHub Kanban issue. Links ADR constraints from foam, produces a task checklist
  before coding. Use when the PRD of multi-PR or architecture work is approved, or
  when the user asks for an implementation plan.
---

# Foam plan authoring

## Role

Turn an **approved PRD** + **Kanban issue** into an implementation **plan**
(`foam/plans/PLAN-NNN-slug.md`) with ADR constraints and a verifiable task checklist.

Single-PR work: a `foam/board` card with `## Goal` and `## Acceptance` (or
`## Done when`) is the contract; PRD + plan only for multi-PR work or an
architecture decision.

| Step | Skill |
| ---- | ----- |
| Issue on board | `cda-kanban` |
| PRD | `cda-prd` (required before plan) |
| Plan | **this skill** |
| Claim + branch + PR | `cda-kanban` workflow B |
| Commit / review | `cda-commit`, `cda-review` |

## Before writing

1. Confirm PRD exists and status is `approved`.
2. Read the PRD and linked ADRs in `foam/decisions/`.
3. Search open PRs for the same issue: `gh pr list --search "#NNN"` (a sandboxed cdamux worker cannot list PRs: say so).
4. Do not start coding until the plan checklist reflects real scope.
5. When `CDA_GRAPHIFY=1` and `graphify-out/graph.json` exists, read `graphify-out/GRAPH_REPORT.md` (or query the graph) before grepping or reading files.

## Plan in Fluffmind (`.fluffmind.toml`)

When `.fluffmind.toml` exists at the repo root, do not run `new-plan.sh` or edit
`foam/plans/` files: follow **`cda-fluffmind`**. Read the PRD with `fluffmind note
read foam/prd/PRD-NNN-slug`, create with `fluffmind note create
foam/plans/PLAN-NNN-slug --template <name>` (or `--stdin`), and tick the checklist
with read → `note write --expect <contentHash>`.

## Create plan from issue

`<skills>` is your agent's skills directory: the folder that holds this skill's folder.

```bash
bash <skills>/cda-plan/scripts/new-plan.sh 42
bash <skills>/cda-plan/scripts/new-plan.sh --status in-progress 42
bash <skills>/cda-plan/scripts/new-plan.sh --dry-run 42
```

Requires `foam/prd/PRD-42-*.md` (create with `cda-prd/scripts/new-prd.sh` first).

## End-to-end feature pipeline

Single-PR work:

```
Card with ## Goal + ## Acceptance       cda-kanban
  → Board: Ready
  → claim → In progress → branch → PR   cda-kanban B
  → verify ## Acceptance + merge
```

Multi-PR work or an architecture decision:

```
Epic issue (Backlog)                    cda-kanban
  → PRD draft → review → approved       cda-prd/scripts/new-prd.sh <epic#>
  → PLAN-NNN, one ## Slices row per PR  cda-plan/scripts/new-plan.sh <epic#>
  → one card per slice, as above, + Plan: [[../plans/PLAN-NNN-slug]] § Slice <n>
  → PRD shipped, plan done, ADR if new technical choice
```

### Batch from chat (several subjects)

When the user lists multiple subjects to analyze and implement in one run, use
**`cda-dev`** instead of repeating this pipeline manually:

```
Chat list → intake Q&A → GO on epic breakdown
  → epic issue + approved PRD + one plan (2+ children)
  → N child cards with ## Acceptance (Ready)
  → parallel workers → PRs open
```

## Plan quality bar

- **Constraints** table lists accepted ADRs — violations need a new ADR.
- **Tasks** are checkboxes an agent can tick during implementation. Write them
  **behaviorally** (a contract that survives refactors): describe *what* each task
  must achieve and its acceptance signal, name the types / signatures / config
  shapes involved, and let the implementer discover the files. **Avoid file paths
  and line numbers** in tasks — they go stale between planning and implementation.
- **Vertical slices.** Order tasks as **tracer bullets** — one thin end-to-end
  slice at a time (interface → implementation → test), not all of layer A then all
  of layer B. See the `cda-tdd` skill.
- **Test plan** declares the **seams under test** up front: the public boundaries
  where behavior is observed (not internals). Use the `cda-codebase` /`cda-tdd`
  vocabulary (seam, interface, depth) and confirm the seams before coding. **Unattended (cda-dev worker):** ask nothing; the seams are those listed in the plan's Test plan. Match
  project conventions (nix develop, CI, etc.).
- **Verification** section completed before merge.
- English for all plan content.

## During implementation

- Tick tasks in the plan as you go.
- Set plan status: `draft` → `in-progress` → `verify` → `done`.
- New architecture choice mid-flight → pause, record ADR, update plan constraints.

## After merge

- Plan status → `done`.
- PRD status → `shipped`.
- Sync `doc/` when the change touched public behavior, API, config/env,
  deployment, or architecture (`cda-docs`); record an ADR via
  `cda-foam` if it was an architectural decision.

See [conventions.md](conventions.md).

## Next

Plan ready and card Ready → `cda-dev` implements it (a cda-dev worker is already there).
