---
title: "feat(cdamux): native Codex adapter, exec --json parse, token cost and stacked sandbox flags"
status: in-progress
priority: P2
updated: 2026-12-20
github_issue: 702
blocked_by: [699, 697]
---

## Goal

Native Codex adapter: `exec --json` parse, token usage turned into estimated cost, native sandbox flags stacked. Slice 7 of epic #678.

Plan: [[../plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 7]] · fast lane brief: the issue comment

## Acceptance

- [ ] The Codex fixture yields the expected events and one token `usage` with an estimated `amount`.
- [ ] `turn.failed` yields `agent.exit` with a failure class.
- [ ] Spawn command carries the stacked sandbox flags (golden); `bash scripts/verify.sh` green.
