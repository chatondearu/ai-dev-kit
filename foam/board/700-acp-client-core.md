---
title: "feat(cdamux): ACP client core, session lifecycle and updates mapped to log events"
status: done
priority: P2
updated: 2026-12-20
github_issue: 700
blocked_by: [673, 695, 696]
---

## Goal

An ACP client library driving one prompt turn over stdio, mapped to log events, tested against a fake ACP agent. Slice 5 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 5]] · fast lane brief: the issue comment

## Acceptance

- [ ] A scripted turn yields the expected `tool.call`, `usage` and `agent.exit` events.
- [ ] A permission request outside the write set is denied and recorded.
- [ ] A closed pipe mid-turn ends with class `infra`, no hang; `bash scripts/verify.sh` green.
