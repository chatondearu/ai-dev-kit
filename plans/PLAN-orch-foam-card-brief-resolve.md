# PLAN — orch.sh takes a foam card as the brief

- **Status**: in-review
- **PRD**: [[../prd/PRD-worker-flow-round-2|PRD worker flow round 2]] (6a-orch)
- **Card**: [[../foam/board/orch-foam-card-brief|orch-foam-card-brief]] (blocked by worker-flow-parity: same `orch.sh`)
- **Date**: 2026-12-11

## Summary

`orch.sh --issue <slug>` on a foam-only card stops before it writes a prompt: the fast lane
reads a brief only through `gh issue view` (`orch_fetch_agent_brief`), which cannot work for
a slug. Three slug runs left an empty `.orch/`, and GitHub issues were then created to carry
the briefs. [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] makes GitHub issues
optional.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| ADR-016 | The card is the source of truth; no `gh issue create` |
| [[../foam/decisions/ADR-002-orch-auto-and-fast-lane\|ADR-002]] | Fast lane: the brief is the contract (amended 2026-12-11: the card is the second brief source) |
| [[../foam/decisions/ADR-006-review-gate-fail-closed-verify\|ADR-006]] | Fail closed: only trusted text becomes the contract |

## Scope

### In scope

Brief resolution and title in `orch_ready_pickup_one`, its error message, tests, the
`cda-dev` skill text.

### Out of scope

pr-fix, graph plans, card format changes.

## Technical approach

- Order when no `plans/PLAN-<id>-*.md`: numeric id → trusted `## Agent Brief` comment
  (unchanged), then the card; slug → the card only, no gh call.
- The card is found with `foam-board.sh path <id> --root <worktree>`: the worktree holds the
  fetched default branch, so only merged content is trusted.
- A card is a brief when its status is `ready` and it has a `## Acceptance` section. Copy it
  to `.orch/brief.md`; take the title from its frontmatter.
- Otherwise block with a message that names the three accepted sources.

## Tasks

- [x] Test (red): slug card with `## Acceptance` and no plan gets a rendered worker prompt
- [x] Card fallback and title
- [x] Error message; `cda-dev` skill text

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A thin card becomes a vague contract | `## Acceptance` required |
| A worker-edited card becomes the contract | Read before the worker runs, from a fresh worktree of the default branch |

## Test plan

- [x] Slug card with acceptance: brief written, no gh call
- [x] Slug card without acceptance, or not `ready`: blocked
- [x] Numeric id with an agent brief: unchanged
- [x] Numeric id without a brief but with a card (`github_issue`): card used

## Verification

- [x] `bash scripts/verify.sh`
