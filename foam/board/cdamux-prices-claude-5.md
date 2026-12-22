---
title: "fix(cdamux): add Claude 5.x rows to prices.tsv"
status: in-progress
priority: P2
updated: 2026-12-21
github_issue: 922
---

## Goal

A tokens-only `usage` event from Opus 5.6, Sonnet 5.6 or Fable 5.2 gets an estimated cost.

Today `cdamux/config/prices.tsv` has no Claude 5.x row (only `claude-opus-4-1`,
`claude-sonnet-4-5`, `claude-haiku-4-5`).

**Prices and model ids come from an official Anthropic source read at implementation time.
Do not guess them or copy a 4.x row.** Context: #920.

## Acceptance

- [ ] Rows for `claude-opus-5-6`, `claude-sonnet-5-6`, `claude-fable-5-2`, ids matching what clients report
- [ ] PR cites the official source URL and the date read
- [ ] `bash scripts/verify.sh` passes
