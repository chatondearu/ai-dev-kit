# PRD — Skill routing: design router, deliberate-only skills, chaining hints

- **Status**: approved
- **Date**: 2026-12-13
- **Tags**: #product #skills

## Problem

Every installed skill puts its name and description in the always-loaded skill
listing. Four design skills cover one job (UI design) and spend four listing
entries. Several skills are only ever started on purpose by the owner, yet the
model is offered them on every turn. Skills that naturally follow one another
(idea → PRD → plan → dev, bug → test → commit) do not say what comes next, so
the agent does not chain them.

Claude Code has no parent/child skill loading. What exists: listing = name +
description; the body loads on invocation; files the body references load on
demand; `disable-model-invocation: true` removes a skill from the model's
listing (user `/` only); an invoked skill stays in the conversation.

## Goals

- [ ] One `cda-design` listing entry replaces `cda-design-{bold,taste,md,audit}`;
      each mode body loads only when chosen
- [ ] Six deliberate-only skills are user-invocable only
- [ ] Skills on the agreed chains end with a short `## Next` hint

## Non-goals

- Rewriting any skill body (moves are verbatim)
- Changing `cda-design-loop` (named by `worker.md`, `verify.sh`, `CDA_DESIGN_LOOP`)
- Per-machine `skillOverrides`
- ADHD support skills (`cda-nopanic`, `cda-where`, `cda-goal`, `cda-body-double`,
  `cda-hyperfocus`, `cda-overwhelm`, `cda-reflect`) stay model-invocable:
  they trigger on natural phrasing

## Requirements

### Functional

- [ ] `skills/design/cda-design/SKILL.md` routes to `modes/bold.md`,
      `modes/taste.md`, `modes/brand.md` (+ `brands/`), `modes/audit.md`.
      No nested file is named `SKILL.md` (`install.sh` and `nix/maid.nix`
      install every directory containing one)
- [ ] Old design skill dirs removed; every reference updated (AGENTS.md,
      `cda-agents` web overlay + `AGENTS.base.md` + SKILL.md, `skills/README.md`,
      `THIRD_PARTY.md`, `docs/recommended.md`)
- [ ] `disable-model-invocation: true` on `cda-floorplan`, `cda-kiss-audit`,
      `cda-standards`, `cda-explore`, `cda-standing`, `cda-unstuck`
- [ ] `## Next` hints on chains: explore→grill→prd→plan→dev→review→commit;
      diagnose→tdd→commit→review; architecture→codebase→grill→prd;
      cda-design→cda-design-loop; triage→dev; where→goal, work→reflect,
      overwhelm→body-double, hyperfocus→where; standing→`/cda-unstuck`.
      A user-only target is written as `Next: /<name>` for the human

### Non-functional

- [ ] `bash scripts/verify.sh` green
- [ ] No orphan reference: `grep -rE 'cda-design-(bold|taste|md|audit)'`
      empty outside `foam/archive`, `archive/`

## Related project memory

- ADRs: [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]]

## Success metrics

- Skill listing loses 3 entries (4 design → 1) and 6 model-visible entries

## Implementation pointer

Cards `design-router`, `skill-user-only`, `skill-next-chains` and their plans.
