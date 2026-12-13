# Documentation layout (canonical)

#product #architecture

English only for all paths below. Do **not** create parallel trees (e.g.
`docs/superpowers/`, random `specs/` folders, PRDs under `skills/`).

| Layer | Path | Role |
| ----- | ---- | ---- |
| Agent memory (MOC, ADRs, catalogs) | `foam/` | Start at [[../index|index.md]] |
| Execution status (kanban) | `foam/board/` | One markdown file per card (ADR-016). GitHub Issues optional. |
| Product requirements | `foam/prd/PRD-NNN-slug.md` | Via `cda-prd`; optional `github_issue` on the card |
| Implementation checklists | `foam/plans/PLAN-NNN-slug.md` | Active issues only; closed → [[../archive/plans/README|foam/archive/plans]] |
| Operator docs (humans) | `doc/` | Via `cda-docs`; mirrors runtime |
| External tools (not vendored) | `docs/recommended.md` | Host CLIs, optional services |
| Subproject operator docs | e.g. `cdamux/docs/` | Scoped to that crate/app |
| Skill internals | `skills/**/SKILL.md` | Behavior contract; link `doc/` / foam |

## Agent protocol

1. Read `AGENTS.md` and [[../index|foam/index.md]].
2. Search `foam/decisions/`, then `foam/prd/`, then `foam/plans/`.
3. User-facing changes → update `doc/` (not foam prose duplicates).

## Historical material

Pre–cda-foam brainstorming from Cursor Superpowers lives under
[[../archive/README|foam/archive/]] when present (read-only context).

## Forbidden patterns

- New PRDs or plans outside `foam/prd/` and `foam/plans/` (a root `prd/` or
  `plans/` is the old layout: `cda-foam/scripts/migrate-layout.sh`).
- New ADRs outside `foam/decisions/`.
- Duplicating operator docs in foam (wikilink instead).
- `docs/superpowers/**` — use foam archive + kit workflows.

Verify layout: skill **cda-doc-hygiene** → `doc-hygiene.sh --check`.

Skills: **cda-foam**, **cda-prd**, **cda-plan**, **cda-docs**, **cda-agents**, **cda-doc-hygiene**.
