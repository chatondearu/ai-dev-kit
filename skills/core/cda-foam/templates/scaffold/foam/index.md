# Project memory

Map of Content (MOC). Start here before product or architecture decisions.

## How to use

1. **New feature** → `cda-prd` → `foam/prd/PRD-NNN-slug.md`, link ADRs.
2. **Implementation** → `cda-plan` → `foam/plans/PLAN-NNN-slug.md`.
3. **Technical choice** → `foam/decisions/ADR-NNN-slug.md`.
4. **Sync kanban** → `import-kanban.sh` refreshes [[features/shipped|shipped]] / [[features/backlog|backlog]].

**Layout verify:** skill **cda-doc-hygiene** → `doc-hygiene.sh --check`.

## Product

- [[product/vision|Vision & positioning]]

## Features

- [[features/index|Feature catalog]]
- [[features/shipped|Shipped]]
- [[features/backlog|Backlog]]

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
