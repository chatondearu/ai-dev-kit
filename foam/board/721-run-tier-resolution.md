---
title: "feat(cdamux): tier resolution with per-role overrides (--tier-<role>, ORCH_TIER_<ROLE>)"
status: done
priority: P2
updated: 2026-12-19
github_issue: 721
---

## Goal

One Rust resolver for the tier of a role (`--tier` > `--tier-<role>` > default) and `cdamux tier resolve`. Slice 2 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 2]] · brief: the issue body

## Acceptance

- [ ] Tier cases of `test_agents.sh` pass in Rust (precedence, role default, clamp, escalate).
- [ ] `cdamux tier resolve` equals `orch_agent_tier` / `orch_tier_flags` on every tier row.
- [ ] `bash scripts/verify.sh` green; `lib/agents.sh` not modified.
