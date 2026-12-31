---
name: cda-prd
description: >-
  Draft or update Product Requirements Documents (PRD) under foam/prd/, linked to a
  GitHub Kanban issue and foam ADRs. Use when scoping work that spans several PRs
  or decides architecture, or when the user asks for a PRD.
---

# Foam PRD authoring

## Role

Turn a **Kanban issue** into a versioned **PRD** (`foam/prd/PRD-NNN-slug.md`) wired to
**foam** (ADRs, product notes) and **cda-kanban** (board status).

| Layer | This skill | Other skills |
| ----- | ---------- | ------------ |
| Issue on board | source material | `cda-kanban` |
| PRD file | **creates / updates** | — |
| ADR constraints | links + confront | `cda-foam` |
| Implementation plan | pointer only | `cda-plan` |

Single-PR work: a `foam/board` card with `## Goal` and `## Acceptance` (or
`## Done when`) is the contract; PRD + plan only for multi-PR work or an
architecture decision.

## Before writing

1. Read `AGENTS.md` and `foam/index.md`.
2. Search existing PRDs: `ls foam/prd/PRD-*` and `grep` keywords.
3. Search foam ADRs: `foam/decisions/`.
4. Search GitHub overlap:
   ```bash
   gh issue list --state all --search "keywords" --limit 20
   gh pr list --state all --search "keywords" --limit 20
   ```
   A sandboxed cdamux worker has no `gh` login: list issues with the command its preamble
   names, if any (no search, no PR list), and say what you could not check.
5. If an accepted ADR contradicts the feature — cite it and ask to supersede.

## PRD in Fluffmind (`.fluffmind.toml`)

When `.fluffmind.toml` exists at the repo root, do not run `new-prd.sh` or edit
`foam/prd/` files: follow **`cda-fluffmind`**. List with `fluffmind note query
--folder foam/prd --keys title,status` (and `foam/decisions` for ADRs), then `note
read` each candidate that may apply (`note search` matches one substring of
id/title only, never bodies). Create with `fluffmind note create
foam/prd/PRD-NNN-slug --template <name>` (or `--stdin` with the template filled
in), and change it with read → `note write --expect <contentHash>`.

## Create PRD from issue

`<skills>` is your agent's skills directory: the folder that holds this skill's folder.

```bash
bash <skills>/cda-prd/scripts/new-prd.sh 42
bash <skills>/cda-prd/scripts/new-prd.sh 42 my-feature-slug
bash <skills>/cda-prd/scripts/new-prd.sh --status approved 42
bash <skills>/cda-prd/scripts/new-prd.sh --dry-run 42
```

Script copies `cda-foam` template, pre-fills GitHub link and Goal from
the issue body, updates `foam/index.md` PRD table when present.

## Manual workflow

1. **Kanban**: ensure issue exists (`cda-kanban` workflow A).
2. **PRD**: run `new-prd.sh <issue#>` or copy `foam/prd/template.md` → `foam/prd/PRD-NNN-slug.md`.
3. Fill: problem, goals, non-goals, requirements, related ADRs (wikilinks).
4. Set status: `draft` → `review` → `approved`.
5. **Board**: move the slice cards to **Ready** only when the PRD is `approved`.
6. Comment on issue with PRD path when ready for implementation.

## PRD quality bar

- Every requirement traceable to issue scope or user scenario.
- **Non-goals** explicit (prevents scope creep).
- **Related project memory** lists real ADR wikilinks — no invented decisions.
- Open questions listed before approval.
- English for all PRD content.

## After approval

- Hand off to **`cda-plan`** for `foam/plans/PLAN-NNN-slug.md`.
- On ship: set status `shipped`.

## Status values

`draft` | `review` | `approved` | `shipped` | `partial` | `backlog`

See [conventions.md](conventions.md) and `cda-foam/conventions.md`.
