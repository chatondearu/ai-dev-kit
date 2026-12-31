# Project memory (Foam)

Structured project memory for humans and AI agents. **Start at
[`index.md`](index.md).**

## Layout

```
foam/           # Knowledge graph (wikilinks)
  board/        # Execution status (one card per file)
  decisions/    # Architecture Decision Records (ADRs)
  product/      # Vision, rules
  architecture/ # Topic guides linked to ADRs
  prd/          # Product Requirements Documents
  plans/        # Implementation plans
```

Single-PR work: a `board/` card with `## Goal` and `## Acceptance` (or `## Done when`)
is the contract; PRD + plan only for multi-PR work or an architecture decision.

## Bootstrap

Installed via **ai-dev-kit** skill `cda-foam` (`<skills>` is your agent's skills
directory, where the kit is installed):

```bash
bash <skills>/cda-foam/scripts/init.sh
```

## Workflows

See skill `cda-foam` and project `AGENTS.md` § Project memory.
