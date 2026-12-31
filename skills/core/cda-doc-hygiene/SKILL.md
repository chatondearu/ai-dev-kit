---
name: cda-doc-hygiene
description: >-
  Verify and clean foam/PRD/plan/doc layout per cda-foam conventions: forbidden
  paths (docs/superpowers), misplaced artifacts, broken plan links, optional GitHub
  archive of closed-issue plans. Use before doc cleanup, after Superpowers sessions,
  or when onboarding project memory on a repo.
---

# Doc hygiene (foam layout)

## Role

Machine + agent guardrails for **project memory layout** (not runtime `doc/` sync —
use **cda-docs** for that).

Canonical rules: `foam/product/documentation-layout.md`, skill **cda-foam**.

## Script

`<skills>` is your agent's skills directory: the folder that holds this skill's folder.

```bash
bash <skills>/cda-doc-hygiene/scripts/doc-hygiene.sh --check          # CI / verify (exit 1 on FAIL)
bash <skills>/cda-doc-hygiene/scripts/doc-hygiene.sh --report         # markdown report for chat
bash <skills>/cda-doc-hygiene/scripts/doc-hygiene.sh --check --gh     # + warn closed issues still in foam/plans/
bash <skills>/cda-doc-hygiene/scripts/doc-hygiene.sh --archive-done --dry-run
bash <skills>/cda-doc-hygiene/scripts/doc-hygiene.sh --archive-done   # git mv closed plans → foam/archive/plans/
```

From ai-dev-kit tree:

```bash
bash skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh --check
```

`DOC_HYGIENE_STRICT=1` — treat warnings as exit 1.

## Agent workflow

1. Run `--report`; cite each FAIL/WARN.
2. **Fix violations** — never create `docs/superpowers/` or PRDs outside `foam/prd/`. A root
   `prd/` / `plans/` → `cda-foam/scripts/migrate-layout.sh <repo>` (ADR-025).
3. Optional: user confirms → `--archive-done --dry-run`, then `--archive-done`;
   update PRD/`AGENTS.md` links from `foam/plans/` to `foam/archive/plans/`.
4. Do **not** delete shipped PRDs or merge plans without user approval.
5. Runtime docs: **cda-docs** check mode if code changed.

## Finished plans archive themselves

`cdamux board reconcile` (`--write` or `--pr`; `--dry-run` lists, `--no-archive` skips)
moves a plan to `foam/archive/plans/` when every card it names is `done`: the `#N` of its
`**GitHub**` line (`#A–#B` is a range) and of the `Issue` column of `## Slices`. A missing
card or a slice without an issue keeps it. Its PRD (`**PRD**` line) moves to
`foam/archive/prd/` with the last plan that names it. Links in tracked Markdown are
rewritten; nothing is deleted. `--archive-done` above is the manual fallback for repos
without cards (closed issue of a `PLAN-<n>`).

## Bootstrap other repos

1. **cda-agents** → `setup-agents.sh --init-foam`
2. Ensure `foam/product/documentation-layout.md` exists (from foam scaffold).
3. Add to `AGENTS.md` § Verify: `doc-hygiene.sh --check`

## Integration

| Skill | Role |
| ----- | ---- |
| `cda-foam` | Layout source |
| `cda-prd` / `cda-plan` | Create artifacts at correct paths |
| `cda-docs` | Operator `doc/` sync |
| `cda-dev` | Orch reads `foam/plans/PLAN-<id>-*`, not the archive |

## Checks (summary)

- Forbidden: `docs/superpowers/`, `.superpowers/sdd`
- `PRD-*.md` only under `foam/prd/` or `foam/archive/prd/` (+ skill templates)
- `PLAN-*.md` only under `foam/plans/` or `foam/archive/plans/` (+ archive/)
- A root `prd/` / `plans/` holding PRDs or plans is misplaced (one FAIL per
  directory)
- Broken backtick links to missing `plans/PLAN-*.md`
- A `ready` card in `foam/board/` has `## Acceptance` or `## Done when`: the card is
  the contract (ADR-016). Other statuses are not linted
- Warning only: a plan whose `## Slices` table has one row is optional ceremony
  (PRD + plan are for multi-PR work or an architecture decision). No warning when a
  `- **Decision**: [[../decisions/ADR-…]]` header line names the decision it carries
- If `foam/`: require `foam/index.md`; warn if layout doc missing
