---
title: "feat(cdamux): AgentAdapter trait and registry for spawn, restore and launch flags"
status: done
priority: P1
updated: 2026-12-19
github_issue: 695
---

## Goal

One `AgentAdapter` trait and registry; the six clients ported behaviour-for-behaviour for spawn, resume, tier flags and prompt argument. Slice 1 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 1]] · fast lane brief: the issue comment

## Acceptance

- [ ] Golden test per client: `spawn`, `resume`, `tier_flags` equal today's strings.
- [ ] `spawn.rs`, `restore.rs`, `tiers.rs` and the prompt-argument site of `worker.rs` have no `match` on a client name.
- [ ] `bash scripts/verify.sh` green; no behaviour change.
