---
title: "feat(cdamux): print-mode stream parser and Claude stream-json adapter"
status: done
priority: P2
updated: 2026-12-20
github_issue: 699
blocked_by: [673, 695, 696]
---

## Goal

`parse` and `usage` of the trait proven on Claude `stream-json`, plus `cdamux adapter ingest`. Slice 4 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 4]] · fast lane brief: the issue comment

## Acceptance

- [ ] The Claude fixture yields the expected events including one usd `usage`.
- [ ] Unknown event types and a missing usage block parse without error.
- [ ] Ingesting a stream twice appends nothing the second time; `bash scripts/verify.sh` green.
