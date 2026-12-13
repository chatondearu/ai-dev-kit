# Documentation layout (canonical)

#product #architecture

English only for all paths below. Do **not** create parallel trees (e.g.
`docs/superpowers/`, random `specs/` folders, PRDs under `skills/`).

| Layer | Path | Role |
| ----- | ---- | ---- |
| Agent memory (MOC, ADRs, catalogs) | `foam/` | Start at [[../index|index.md]] |
| Execution status (kanban) | `foam/board/` | One markdown file per card; SoT ([[../decisions/ADR-016-foam-first-kanban|ADR-016]]). GitHub Issues optional. GitHub Projects is not SoT. |
| Product requirements | `foam/prd/PRD-NNN-slug.md` | Via `cda-prd`; optional `github_issue` on the card ([[../decisions/ADR-025-foam-holds-prd-and-plans|ADR-025]]) |
| Implementation checklists | `foam/plans/PLAN-NNN-slug.md` | Active issues only; closed → [[../archive/plans/README|foam/archive/plans]] |
| Operator docs (humans) | `doc/` | Via `cda-docs`; mirrors runtime |
| External tools (not vendored) | `docs/recommended.md` | Host CLIs, optional services |
| Subproject operator docs | e.g. `cdamux/docs/` | Scoped to that crate/app |
| Skill internals | `skills/**/SKILL.md` | Behavior contract; link `doc/` / foam |

## Agent protocol

1. Read `AGENTS.md` and [[../index|foam/index.md]].
2. Search `foam/decisions/`, then `foam/prd/`, then `foam/plans/`.
3. User-facing changes → update `doc/` (not foam prose duplicates).

## Transition (ADR-025)

Tooling reads `foam/prd` and `foam/plans` first, then the root `prd/` and
`plans/`. Migrate a project with
`skills/core/cda-foam/scripts/migrate-layout.sh <repo> [--dry-run]`. **This kit
has not migrated yet** (follow-up): its existing PRDs and plans are still under
the root directories.

## Historical material

Pre–cda-foam brainstorming from Cursor Superpowers lives under
[[../archive/README|foam/archive/]] (read-only context; canonical specs are
PRD/plan/ADR/`doc/`).

## Forbidden patterns

- New PRDs or plans outside `foam/prd/` and `foam/plans/`.
- New ADRs outside `foam/decisions/`.
- Duplicating operator docs in foam (wikilink instead).
- `docs/superpowers/**` (removed; use foam archive + kit workflows).

Skills: **cda-foam**, **cda-prd**, **cda-plan**, **cda-docs**, **cda-agents**, **cda-doc-hygiene**.
