# Project memory

Map of Content (MOC). Start here before product or architecture decisions.

## How to use

1. **Single-PR work** → a `foam/board/` card (one per file) with `## Goal` and
   `## Acceptance` (or `## Done when`) is the contract.
2. **Multi-PR work or an architecture decision** → `cda-prd` → `foam/prd/PRD-NNN-slug.md`,
   then `cda-plan` → `foam/plans/PLAN-NNN-slug.md`, link ADRs.
3. **Technical choice** → `foam/decisions/ADR-NNN-slug.md`.

**Layout verify:** skill **cda-doc-hygiene** → `doc-hygiene.sh --check`.

## Product

- [[product/vision|Vision & positioning]]

## Architecture

- _(Add topic notes under `foam/architecture/` and link ADRs here.)_

## Decisions (ADRs)

Index: [[decisions/index|All ADRs]]

_(No ADRs yet — copy [[decisions/ADR-template|ADR-template]] to record the first decision.)_

## PRDs & plans

| PRD | Status |
| --- | ------ |
| _(none yet)_ | |

- PRD template: `foam/prd/template.md`
- Plan template: `foam/plans/template.md`

## Tags

`#product` `#architecture` `#deployment` `#data` `#auth`
