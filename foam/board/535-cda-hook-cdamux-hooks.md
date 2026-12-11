---
title: "refactor(cdamux): port cdamux session hooks to cda-hook"
status: in-progress
priority: P1
updated: 2026-12-11
github_issue: 535
blocked_by: [534]
---

## Goal

status, session-start, ledger and subagent hooks run as `cda-hook`; the broker and `cdamux-hooks wire` call it; the cdamux package has no node.

Plan: [[../../plans/PLAN-535-cda-hook-cdamux-hooks|PLAN-535]] · PRD: [[../../prd/PRD-533-node-free-kit-hooks|PRD-533]] · epic #533
