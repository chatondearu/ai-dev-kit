# Foam plan — conventions

## Naming

- File: `foam/plans/PLAN-NNN-short-slug.md` — **NNN = GitHub issue number** (same as PRD)
- Title: `# PLAN-NNN — Feature title`
- Must link to `foam/prd/PRD-NNN-*.md`

## Kanban linkage

| Plan status | Board Status |
| ----------- | ------------ |
| `draft` | Ready (PRD approved, plan being written) |
| `in-progress` | **In progress** (claimed) |
| `verify` | **In review** (PR open, final checks) |
| `done` | **Done** (merged) |

## Claim protocol

Claim a `ready` card (single-PR work needs no plan). Follow
`cda-kanban` workflow B: comment `Claimed for implementation.`,
move card, create branch `<type>/<issue#>-<slug>`.

## PRD without plan

Not a state to ship from: multi-PR work has both, single-PR work has neither (the
card is the contract). `cda-doc-hygiene` warns on a plan with a single slice.
