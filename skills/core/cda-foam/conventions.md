# Foam project memory — conventions

## Paths

All paths are **repo root** relative:

| Path | Purpose |
| ---- | ------- |
| `foam/` | Knowledge graph (not `docs/foam/`) |
| `foam/board/` | Execution status (one card per file; ADR-016). Skip `README.md` and `_*.md`. **Privacy:** this repo only — no host paths, other-project inventories, personal data, or secrets |
| `foam/prd/` | Product requirements (ADR-025; a root `prd/` is the old layout) |
| `foam/plans/` | Implementation plans (ADR-025; a root `plans/` is the old layout) |
| `.foam/templates/` | Foam VS Code snippet templates |

## ADR naming

- File: `foam/decisions/ADR-NNN-short-slug.md` (NNN zero-padded to 3 digits)
- Title: `# ADR-NNN — Short title`
- Status: `proposed` | `accepted` | `deprecated` | `superseded`
- Always include: Context, Decision, Alternatives considered, Consequences
- Supersede by linking the replacement ADR; never silently delete old ADRs

## PRD naming

- File: `foam/prd/PRD-NNN-short-slug.md` (NNN = GitHub issue number when applicable)
- Status: `draft` | `review` | `approved` | `shipped` | `partial` | `backlog`

## Plan naming

- File: `foam/plans/PLAN-NNN-short-slug.md`
- Status: `draft` | `in-progress` | `verify` | `done`
- Must link to PRD and list ADR constraints in a table

## Wikilinks

Foam wikilinks connect notes:

```markdown
[[decisions/ADR-001-example|ADR-001]]
[[prd/PRD-042-feature|PRD-042]]
```

Tags at top of notes: `#product` `#architecture` `#deployment` etc.

## Language

- **All** foam, PRD, plan, and ADR content: **English**
- Code comments: English (project may have other rules)
- Chat with user: follow user language

## What deserves an ADR

Record when:

- Choosing between multiple valid architectures
- Constraint will bind future work (transport, auth, storage, deploy)
- Rejected alternative might be proposed again

Do **not** create an ADR for every closed issue — the board card records it.

## AGENTS.md

Use skill **`cda-agents`** to create or refresh the repo-root
`AGENTS.md` (mandatory foam + kanban workflow, stack overlays). After
`init.sh`, the managed block is written automatically when the skill is
installed.

Re-run when ai-dev-kit workflow changes:

`<skills>` is your agent's skills directory: the folder that holds this skill's folder.

```bash
bash <skills>/cda-agents/scripts/setup-agents.sh --type auto --force
```

Point agents to `foam/index.md`. Update § Project-specific notes when durable
facts change.
