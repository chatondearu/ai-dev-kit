---
title: "feat(cdamux): native Gemini adapter, hooks, stream-json and stacked sandbox"
status: done
priority: P2
updated: 2026-12-24
github_issue: 704
blocked_by: [699, 697]
---

## Goal

Native Gemini adapter: hooks, `stream-json` parse, stacked `--sandbox`; ACP stays the fallback. Slice 9 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 9]] · fast lane brief: the issue comment

## Acceptance

- [x] The Gemini fixture yields the expected events and one token `usage` with an estimated `amount`.
- [x] Hook payload fixtures become `tool.call` with the decision.
- [x] Spawn command carries the stacked sandbox flag (golden); `bash scripts/verify.sh` green.

## Follow-up

Writing `hooks_settings()` into a worker's Gemini `settings.json` and routing `cda-hook` stdin to
`AgentAdapter::hook()` are rendered and tested only; they wait for the live check (#741), like the
other native flags of `client_sandbox`.
