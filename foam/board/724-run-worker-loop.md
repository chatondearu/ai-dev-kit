---
title: "feat(cdamux): cdamux run --repo R --issue N — worker loop from worktree to PR (no review, no merge)"
status: in-progress
priority: P2
updated: 2026-12-20
github_issue: 724
blocked_by: [720, 723, 677]
---

## Goal

`cdamux run --repo R --issue N`: implement, verify, fix, open the PR, all as events. Slice 5 of epic #679 (the core, risk H).

Plan: [[../plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 5]] · brief: the issue body

## Acceptance

- [ ] Fixture repo + stub agent ends with a branch, green verify and a PR; the log rebuilds the same `proj tasks`.
- [ ] Translated loop cases pass (iteration cap, fix hop, merged-mid-run, open-PR step).
- [ ] Heartbeat (`ORCH_HEARTBEAT_SECS`) and `kind=error` blocked notices as in bash (ADR-031 §9).
- [ ] `bash scripts/verify.sh` green; no `orch.sh` or `lib/*.sh` modified.

Sizing: likely over 1 500 lines. Land as two PRs under this issue: (a) worktree + context assembly, (b) loop state machine + open-PR step + `run.*` events; (a) is the part #723 does not need.
