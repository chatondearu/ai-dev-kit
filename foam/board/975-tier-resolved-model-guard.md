---
title: "feat(cdamux): resolved-model guard for the Claude tier rows (tier policy slice 2)"
status: ready
priority: P1
updated: 2026-12-22
github_issue: 975
---

## Goal

Keep the model aliases and catch at launch a CLI that resolves one to the wrong model. Part of #973.

Study: [[../research/tier-policy-2026-12|tier policy]] § c.4, § f 2 · brief: issue body

## Acceptance

- [ ] A stub CLI that resolves `sonnet` to an older model makes `--dry-run` print the mismatch.
- [ ] The run records the resolved model id; the docs alias table is updated.
