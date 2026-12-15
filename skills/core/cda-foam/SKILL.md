---
name: cda-foam
description: >-
  Bootstrap and maintain a Foam-style project memory graph (ADR, PRD, plans,
  foam/board) at repo-root foam/. Execution status is foam/board (ADR-016), not
  GitHub Projects. Use when starting project memory, recording architecture
  decisions, drafting PRDs/plans, one-shot mapping GH issues to board cards, or
  before product/architecture changes so the agent can challenge accepted ADRs.
---

# Foam project memory

## What this is

A **versioned knowledge graph** in Markdown (wikilinks `[[note]]`) so agents and
humans share the same memory:

| Layer | Path | Role |
| ----- | ---- | ---- |
| **Foam graph** | `foam/` | MOC, ADRs, product notes, feature catalog |
| **PRD** | `foam/prd/` | What / why per feature |
| **Plan** | `foam/plans/` | How / when (checklist derived from PRD) |
| **Kanban** | `foam/board/` | Execution status (ADR-016; use `cda-kanban`) |

**Board privacy:** one board = this repository. Never commit host paths,
other-project inventories, personal data, or secrets into `foam/board`
(or kit plans/ADRs that describe boards). Runtime discovery (`cdamux
projects`, `$CDAMUX_HOME`) stays on the operator machine.

`foam/` is **agent decision memory**. User-facing docs may live elsewhere (`doc/`,
`README.md`) — do not duplicate; link from `foam/` when needed.

## Memory in Fluffmind (`.fluffmind.toml`)

When `.fluffmind.toml` exists at the repo root, the mapped folder lives in a
Fluffmind vault: follow **`cda-fluffmind`** instead of reading, grepping or
writing files under it. The protocol below is the same; the ADR/PRD search becomes
`fluffmind note query --folder foam/decisions --keys title,status` (or `foam/prd`)
then `note read` of each candidate that may apply (`note search` matches one
substring of id/title only, never bodies). ADR/PRD/plan writes become `note create
--template` / `note write --expect`. The scripts here (`init.sh`, `import-*.sh`,
`migrate-layout.sh`) write files: do not run them in a mapped repo.

## Bootstrap a repository

Prefer **`cda-agents`** for a full bootstrap (`AGENTS.md` + optional foam):

```bash
bash ~/.cursor/skills/cda-agents/scripts/setup-agents.sh --type auto --init-foam
```

Or foam scaffold only:

```bash
# preview
bash "$(dirname "$0")/scripts/init.sh" --dry-run

# scaffold (never commits — you git add/commit when ready)
bash "$(dirname "$0")/scripts/init.sh"

# import closed/open issues from GitHub into foam/features/
bash "$(dirname "$0")/scripts/import-kanban.sh"

# one-shot map of open GH issues → foam/board cards (not a loop)
bash "$(dirname "$0")/scripts/import-board.sh"
```

`init.sh` copies templates only. It does **not** run `git commit` — you decide
when to commit the scaffold. Existing paths are skipped; `--force` overwrites
template files in place and never deletes anything.

## Protocol (every product/architecture/design task)

Single source: `AGENTS.md`, rules and `cda-agents` summarize this and link here.

1. Read `AGENTS.md` and `foam/index.md` (Map of Content).
2. Search `foam/decisions/` for related ADRs (grep tags or keywords).
3. Search `foam/prd/` and `foam/plans/` for related specs. A root `prd/` or
   `plans/` is the old layout (§ Migrate the layout).
4. Search **GitHub** for overlapping work before deciding or coding:
   ```bash
   gh issue list --state all --search "keywords" --limit 20
   gh pr list --state all --search "keywords" --limit 20
   ```
5. If an issue, PR, ADR, or PRD already covers the topic — read it and
   **confront** the new proposal with recorded decisions. Cite sources.
6. Check the **out-of-scope register** (`foam/features/out-of-scope.md`): if this
   feature was already ruled out, surface that decision (and its reason) instead of
   re-proposing it. Reopen only as a conscious, justified exception.
7. If the user requests something that **contradicts an accepted ADR**, cite the
   ADR and ask whether to supersede it (new ADR required).
8. After shipping or deciding: update foam, Kanban, `AGENTS.md`, and user-facing
   `doc/` (via `cda-docs`) when the change affects any of them.

## Workflows

### A — New feature

Issue → PRD → plan → PR: see `cda-plan` § End-to-end feature pipeline.

### B — Architecture decision

1. Copy `foam/decisions/ADR-template.md` → `foam/decisions/ADR-NNN-slug.md`.
2. Fill context, decision, **alternatives rejected**, consequences.
3. Add row to `foam/decisions/index.md` and `foam/index.md`.
4. Link from relevant `foam/architecture/*.md` notes.

### B2 — Rule a feature out of scope

When a feature request is **declined** (not deferred — genuinely ruled out),
append one entry to `foam/features/out-of-scope.md` (create it lazily) so the
decision is queryable and the same request doesn't resurface unchallenged:

```markdown
## <feature name>
- **Ruled out:** <date> — <who/where decided>
- **Why:** <the load-bearing reason a future proposer needs>
- **Revisit if:** <the condition that would reopen it, or "—">
- **Refs:** [[decisions/ADR-NNN-slug|ADR-NNN]] / #issue
```

This is the dedup register the agent protocol checks before proposing. A *rejected
alternative within a decision* still belongs in that ADR's "alternatives rejected";
out-of-scope.md is for whole features ruled beyond the product's scope. Don't dump
every "not now" here — only conscious scope decisions worth defending later.

### C — Sync shipped/backlog catalogs

```bash
bash scripts/import-kanban.sh          # refresh shipped + backlog indexes
bash scripts/import-kanban.sh --dry-run
```

Regenerates `foam/features/shipped.md` and `foam/features/backlog.md` from
`gh issue list`. Re-run after milestones or when onboarding a repo.

### C1 — One-shot map onto `foam/board/` (not a loop)

```bash
bash scripts/import-board.sh           # create missing foam/board/{N}-*.md
bash scripts/import-board.sh --dry-run
```

Maps open `gh issue list` rows to cards with `github_issue` set and
`status: backlog`. **Does not overwrite** existing cards. Run once when
adopting foam-first kanban, then stop writing GitHub Projects. Status after
that lives on the files (`cda-kanban` `foam-board.sh`).

### C2 — Doc layout verify

```bash
bash ~/.cursor/skills/cda-doc-hygiene/scripts/doc-hygiene.sh --check
bash ~/.cursor/skills/cda-doc-hygiene/scripts/doc-hygiene.sh --report --gh
```

Skill **cda-doc-hygiene** — catches misplaced Superpowers trees, broken plan links,
closed issues still under `foam/plans/`, and a root `prd/` or `plans/`. See
`foam/product/documentation-layout.md`.

### C3 — Migrate the layout (ADR-025)

PRDs and plans live under `foam/`. Tooling reads only those paths. To move a
project off a root `prd/` or `plans/`, from a clean tree:

```bash
bash scripts/migrate-layout.sh <repo> --dry-run
bash scripts/migrate-layout.sh <repo>
```

It `git mv`s both directories under `foam/` (merging file by file, refusing a
name clash), rewrites links and path mentions, prints a summary and never
commits. Markdown links (including `doc/` and `DESIGN.md`) are rewritten; non-markdown
files (CI, code) are listed for a manual check.

### D — Import historical decisions (one-off)

For mature repos: read closed issues + CHANGELOG + `AGENTS.md` gotchas → distill
into ADRs and PRDs (do not dump every issue as an ADR).

## Integration with cda-kanban

| Kanban | Foam |
| ------ | ---- |
| `foam/board/*.md` | Execution status (SoT) |
| Optional `github_issue` | PRD source (`cda-prd`) |
| Status Ready | PRD `approved` + plan exists (`cda-plan`) |
| Status Done | PRD `shipped`, plan `done` |
| Epic / backlog | `foam/features/backlog.md` + PRDs |
| Claim + branch | Plan checklist drives tasks |

## Layout (repo root)

```
foam/
  index.md              # start here
  README.md
  board/                # execution status (one file per card; ADR-016)
  decisions/            # ADRs
  product/                # vision, rules
  features/               # shipped / backlog catalog
  architecture/           # topic guides (optional)
  prd/                    # PRDs (ADR-025)
  plans/                  # implementation plans
.foam/templates/          # Foam editor templates
.cursor/rules/
  product-memory.mdc      # project rule (copied on init)
```

## Additional material

- [conventions.md](conventions.md) — naming, statuses, tags
- [reference.md](reference.md) — ADR/PRD/plan templates explained
- [templates/scaffold/](templates/scaffold/) — files copied by `init.sh`
