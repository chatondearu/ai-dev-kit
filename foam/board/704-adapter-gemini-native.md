---
title: "feat(cdamux): native Gemini adapter, hooks, stream-json and stacked sandbox"
status: ready
priority: P3
updated: 2026-12-19
github_issue: 704
blocked_by: [699, 701, 687, 697]
---

## Goal

Native Gemini adapter: hooks, `stream-json` parse, stacked `--sandbox`; ACP stays the fallback. Slice 9 of epic #678.

Plan: [[../plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 9]] · fast lane brief: the issue comment

## Acceptance

- [ ] The Gemini fixture yields the expected events and one token `usage` with an estimated `amount`.
- [ ] Hook payload fixtures become `tool.call` with the decision.
- [ ] Spawn command carries the stacked sandbox flag (golden); `bash scripts/verify.sh` green.
