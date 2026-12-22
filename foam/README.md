# Project memory (Foam)

Structured project memory for humans and AI agents. **Start at
[`index.md`](index.md).**

## Layout

```
foam/           # Knowledge graph (wikilinks)
  board/        # Execution status (one card per file)
  decisions/    # Architecture Decision Records (ADRs)
  product/      # Vision, rules, documentation layout
  out-of-scope.md # Features ruled out
  architecture/ # Topic guides linked to ADRs
  archive/      # Read-only historical notes (see archive/README.md)
  prd/          # Product Requirements Documents
  plans/        # Implementation plans
```

Single-PR work: a `board/` card with `## Goal` and `## Acceptance` (or `## Done when`)
is the contract; PRD + plan only for multi-PR work or an architecture decision.

## Bootstrap

Installed via **ai-dev-kit** skill `cda-foam`:

```bash
bash ~/.cursor/skills/cda-foam/scripts/init.sh
```

## Workflows

See skill `cda-foam` and project `AGENTS.md` § Project memory.
