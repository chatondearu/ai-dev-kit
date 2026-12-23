---
title: "feat(kit): parent escalation rule with recorded reason class (tier policy slice 4)"
status: ready
priority: P2
updated: 2026-12-22
github_issue: 977
---

## Goal

The parent raises one rung, once, in a fresh run, only on a capability failure. Part of #973.

Study: [[../research/tier-policy-2026-12|tier policy]] § d.1–d.3 · brief: issue body

## Acceptance

- [x] The skill holds the decision table; the start-high list is in the spec template.
- [x] A test shows the loop still never climbs; a raise appears in the digest with its class.
- [x] A second failure at `large` produces an ask, not a spawn.
- [x] ADR-024 amended with the parent rule.
