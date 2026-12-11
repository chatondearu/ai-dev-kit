---
title: "refactor(cda-kiss): port kiss hooks to cda-hook; install.sh without node"
status: in-progress
priority: P1
updated: 2026-12-11
github_issue: 536
blocked_by: [534]
---

## Goal

kiss hooks (incl. ROUTING / ORCH_ROUTING) run as `cda-hook kiss …`; install.sh finds or builds `cda-hook`, else warns; `with-node.sh` removed once #535 no longer uses it.

Plan: [[../../plans/PLAN-536-cda-hook-kiss-hooks|PLAN-536]] · PRD: [[../../prd/PRD-533-node-free-kit-hooks|PRD-533]] · epic #533
