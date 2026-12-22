# Foam PRD — conventions

## Naming

- File: `foam/prd/PRD-NNN-short-slug.md` — **NNN = GitHub issue number**
- Title: `# PRD-NNN — Feature title`

## Kanban linkage

| PRD status | Suggested board Status |
| ---------- | ---------------------- |
| `draft`, `backlog` | Backlog |
| `review` | Backlog or Ready (team choice) |
| `approved` | **Ready** (pickable) |
| `shipped` | **Done** (via merged PR) |

## Issue → PRD mapping

One PRD on the **epic** issue. Its children are slices of the epic plan
(`foam/plans/PLAN-<epic#>-…`), each a card with `## Acceptance` — no child PRDs.

## When to skip a PRD

Single-PR work: the card is the contract (SKILL.md § Role). Still search ADRs and
open PRs before coding.
