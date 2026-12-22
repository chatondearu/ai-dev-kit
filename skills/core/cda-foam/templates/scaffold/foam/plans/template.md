# PLAN-XXX — [Feature title]

- **Status**: draft | in-progress | verify | done
- **PRD**: [[../prd/PRD-XXX-slug|PRD-XXX]]
- **GitHub**: [#N](https://github.com/OWNER/REPO/issues/N)
- **Date**: YYYY-MM-DD

## Summary

One paragraph from the PRD.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-001-...|ADR-001]] | … |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- …

### Out of scope

- …

## Technical approach

_(Layers / packages / key files.)_

## Slices

One PR each. A single slice needs no plan: use a card. Exception: an architecture
decision; add `- **Decision**: [[../decisions/ADR-NNN-slug]]` to the header.

| Slice | Issue | Blocked by | Tasks |
| ----- | ----- | ---------- | ----- |
| 1 | #… | none | … |
| 2 | #… | 1 | … |

## Tasks

- [ ] …

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| … | … |

## Test plan

- [ ] …

## Verification

- [ ] Lint / test / build per project conventions
- [ ] Update foam / ADR if a new decision was made
