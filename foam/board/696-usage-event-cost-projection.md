---
title: "feat(cdamux): usage event, price table and cost projection"
status: done
priority: P1
updated: 2026-12-20
github_issue: 696
blocked_by: [673]
---

## Goal

A `usage` event per turn, a price table for token-only clients, a `cost` projection and `cdamux cost`. Slice 2 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 2]] · fast lane brief: the issue comment

## Acceptance

- [ ] A fixture log folds to the expected cost by agent, task and day; `proj/` rebuilds it.
- [ ] A token-only event gets an estimated `amount`; an unknown model gives tokens and no amount.
- [ ] `bash scripts/verify.sh` green.
