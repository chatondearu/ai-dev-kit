# PLAN — Decouple the kit from cdamux, open the contract

- **Status**: in-progress
- **PRD**: [[../prd/PRD-kit-cdamux-decoupling|PRD]]
- **Decision**: [[../decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]]
- **Date**: 2027-01-02

## Summary

Two independent tracks: take the kit and cdamux apart, and prove then open the contract a
client needs. The 3-day experiment runs first on the client track: it says which data the
contract lacks.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]] | No fork; no private route for a client; profile from the host only |
| [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Worker sandbox unchanged |
| [[../decisions/ADR-019-worker-permission-boundary|ADR-019]] | No tailnet API without a token; escalation, never relay |

## Slices

One PR each. The first three are this week's work (week of 2027-01-02).

| Slice | Card | Blocked by | Week |
| ----- | ---- | ---------- | ---- |
| 0. 3-day experiment: readable read-only view | [[../board/decouple-0-view-experiment|card]] | none | yes |
| 1. Neutral parent protocol in the skills | [[../board/decouple-1-neutral-parent-protocol|card]] | none | yes |
| 2. Orchestration skill moves under `cdamux/` | [[../board/decouple-2-cdamux-skills|card]] | none | yes |
| 3. Kit install without the `cdamux/` tree | [[../board/decouple-3-kit-hooks|card]] | 1, 2 | no |
| 4. Kit profile instead of compiled-in paths | [[../board/decouple-4-kit-profile|card]] | 2 | no |
| 5. Event feed over the tailnet API | [[../board/decouple-5-tailnet-events|card]] | 0 | no |
| 6. `say` and `answer` over the tailnet API | [[../board/decouple-6-tailnet-say-answer|card]] | 5 | no |

The readable client itself is planned after slice 0, which decides which one.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The experiment shows the pain is diffs or editing | Stop the client track and re-open the client choice (study, "3 days") |
| A profile widens the push guard | Host config only; tests with a hostile worktree |
| Skills lose the orchestrator behaviour | Preamble keeps giving the exact commands; kit rule checks stay green |

## Test plan

- [ ] Install test with a temporary `HOME` and no cdamux
- [ ] `bash scripts/verify.sh` on every slice

## Verification

- [ ] Update foam and `AGENTS.md` after each slice
