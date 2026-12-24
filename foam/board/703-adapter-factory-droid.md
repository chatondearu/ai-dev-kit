---
title: "feat(cdamux): Factory droid client adapter (credits, stream-json, hooks)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 703
blocked_by: [699, 697]
---

## Goal

Factory `droid` as a first-class client: spawn, resume, tiers, stream parse, credit usage. Slice 8 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 8]] · fast lane brief: the issue comment

## Acceptance

- [x] The Factory fixture yields the expected events and one `credits` `usage`.
- [x] `worker spawn --tier medium` on a `factory` entry builds the expected command (golden).
- [ ] Live turn on a host with `droid`, else an `ask`; `bash scripts/verify.sh` green.
