---
title: "chore(cdamux): refresh non-Claude tier rows and the price table (tier policy slice 5)"
status: in-review
priority: P2
updated: 2026-12-23
github_issue: 978
---

## Goal

Correct the stale non-Claude tier rows and `prices.tsv`. Part of #973.

Decisions in #973 (2026-12-22):

- `gemini` rows move to `agy` (Antigravity); keep the old `gemini` rows, marked deprecated.
- `cursor-agent --list-models` on the host lists `grok-4.7`, `grok-4.6`, `grok-4.5`, `claude-opus-5-6`, `claude-fable-5-2`, `gpt-6.x` and `gemini-4-*`, no suffixed `grok-4.7-*` slug: correct the rows to those names.
- Q5: the orchestrator's own model is measured only in the pilot; nothing is changed.

Study: [[../research/tier-policy-2026-12|tier policy]] § c.4 · brief: issue body

## Acceptance

- [ ] `test_agents.sh` keeps both tables identical; every row has a dated verified or unverified comment.
- [ ] `prices.tsv` has rows for every model named in `tiers.tsv`.
- [ ] ADR-010 §7 amended; ADR-030 only if the price schema changes.
