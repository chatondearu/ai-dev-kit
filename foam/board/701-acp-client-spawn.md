---
title: "feat(cdamux): generic acp client, spawn any ACP CLI under the sandbox"
status: done
priority: P2
updated: 2026-12-20
github_issue: 701
blocked_by: [700, 697]
---

## Goal

`client = "acp"`: spawn any ACP CLI from one `[agents.<name>]` block under the cdamux sandbox. Slice 6 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 6]] · fast lane brief: the issue comment

## Acceptance

- [ ] An `acp` entry spawns on a throwaway tmux server; a message becomes a `session/prompt` turn with `agent.turn` and `usage` events.
- [ ] The worker cannot write outside its worktree.
- [ ] Live check on one real ACP CLI recorded, or an `ask` if none installed; `bash scripts/verify.sh` green.
