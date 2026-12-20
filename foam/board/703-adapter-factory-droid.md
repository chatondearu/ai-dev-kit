---
title: "feat(cdamux): Factory droid client adapter (credits, stream-json, hooks)"
status: in-progress
priority: P3
updated: 2026-12-20
github_issue: 703
blocked_by: [699, 697]
---

## Goal

Factory `droid` as a first-class client: spawn, resume, tiers, stream parse, credit usage. Slice 8 of epic #678.

Plan: [[../plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 8]] · fast lane brief: the issue comment

## Acceptance

- [ ] The Factory fixture yields the expected events and one `credits` `usage`.
- [ ] `worker spawn --tier medium` on a `factory` entry builds the expected command (golden).
- [ ] Live turn on a host with `droid`, else an `ask`; `bash scripts/verify.sh` green.
