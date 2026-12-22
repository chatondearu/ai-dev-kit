---
title: "fix(kit): worktrees start without mise/direnv/Claude trust prompts"
status: done
priority: P1
updated: 2026-12-11
github_issue: 531
blocked_by: [530]
---

## Goal

A worktree inherits trust from its source repo and starts its agent with no prompt; nothing outside owner roots gets trust.

Plan: [[../archive/plans/PLAN-531-worktree-trust-preflight|PLAN-531]] · PRD: [[../archive/prd/PRD-530-toolchain-policy-and-worktree-trust|PRD-530]]
