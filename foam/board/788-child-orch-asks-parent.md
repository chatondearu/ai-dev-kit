---
title: "fix(cdamux): child project orchestrator asks its parent, and digest and peek see child orchestrators"
status: done
priority: P1
updated: 2026-12-20
github_issue: 788
---

## Goal

A child project orchestrator sends owner questions as `--kind ask` to its parent, and the parent sees it in `digest` and `worker peek`. Must land with or before #769.

Plan: [[../archive/plans/PLAN-788-child-orch-asks-parent|PLAN-788]] · brief: the issue body

## Acceptance

- [ ] Skill rule in `cda-orchestrator` (parent → `--kind ask` to parent; no parent → Fil text); no contradicting line left.
- [ ] A child's boot prompt names `--kind ask` and its parent id, at `orch new --child` and `restart --fresh` (tests); a root keeps Fil text (test).
- [ ] `cdamux digest` prints a child orchestrator row and its unanswered ask (test).
- [ ] `cdamux worker peek <child orch>` works for its parent, refused for others (test).
- [ ] `bash scripts/verify.sh` green.
