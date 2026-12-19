---
title: "docs(kit): foam diet — a card with Acceptance is the contract, PRD and plan only for multi-PR work (ADR-016/021 final wording)"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 764
blocked_by: [732, 759, 761]
---

## Goal

Card = contract; PRD and plan for multi-PR work; card lint; ADR-016 and ADR-021 final wording. Slice 2 of epic #682.

Plan: [[../plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 2]] · brief: first comment of the issue

## Acceptance

- [ ] Skills and templates say the rule in one sentence each.
- [ ] The card lint fails a `ready` card without Acceptance or Done when and passes the current ready cards.
- [ ] ADR-016 and ADR-021 carry the final wording; `bash scripts/verify.sh` green.
