---
title: "feat(cdamux): cdamux run --repo R --issue N — worker loop from worktree to PR (no review, no merge)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 724
blocked_by: [720, 723, 677]
---

## Goal

`cdamux run --repo R --issue N`: implement, verify, fix, open the PR, all as events. Slice 5 of epic #679 (the core, risk H).

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 5]] · brief: the issue body

## Acceptance

- [x] Fixture repo + stub agent ends with a branch, green verify and a PR; the log rebuilds the same `proj tasks`.
- [x] Translated loop cases pass (iteration cap, fix hop, merged-mid-run, open-PR step).
- [x] Heartbeat (`ORCH_HEARTBEAT_SECS`) and `kind=error` blocked notices as in bash (ADR-031 §9).
- [ ] `bash scripts/verify.sh` green; no `orch.sh` or `lib/*.sh` modified.

Slice 5b (PR under this issue): `cdamux-core::run_issue` + `run_issue_host`, `cdamux run --issue N`. Not wired: steer polling and the silence watchdog (`launch::launch` blocks until the agent ends), review gate and grounding verifier (epic #681).

Sizing: likely over 1 500 lines. Land as two PRs under this issue: (a) worktree + context assembly, (b) loop state machine + open-PR step + `run.*` events; (a) is the part #723 does not need.
