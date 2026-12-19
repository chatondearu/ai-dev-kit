---
title: "feat(cdamux): cdamux run --repo R --issue N — worker loop from worktree to PR (no review, no merge)"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 724
blocked_by: [720, 723, 677]
---

## Goal

`cdamux run --repo R --issue N`: implement, verify, fix, open the PR, all as events. Slice 5 of epic #679 (the core, risk H).

Plan: [[../plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 5]] · brief: the issue body

## Acceptance

- [ ] Fixture repo + stub agent ends with a branch, green verify and a PR; the log rebuilds the same `proj tasks`.
- [ ] Translated loop cases pass (iteration cap, fix hop, merged-mid-run, open-PR step).
- [ ] `bash scripts/verify.sh` green; no `orch.sh` or `lib/*.sh` modified.
