---
title: "fix(cdamux): cda-hook crate and Rust worker guards; orch.sh no longer needs node"
status: in-progress
priority: P0
updated: 2026-12-10
github_issue: 534
---

## Goal

`cda-hook push-guard|codex-guard|agy-hook` replace the `.mjs` guards; both settings templates and orch.sh run with no node on PATH, still fail closed.

`cda-hook push-guard` must carry the explicit own-branch push rule, the `gh auth setup-git` credential helper rule and the `--unguarded` semantics from [[worker-writer-flow]] (ADR-019 amendment 2026-12-10).

Plan: [[../../plans/PLAN-534-cda-hook-worker-guards|PLAN-534]] · PRD: [[../../prd/PRD-533-node-free-kit-hooks|PRD-533]] · epic #533
