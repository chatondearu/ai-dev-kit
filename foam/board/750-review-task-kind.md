---
title: "feat(cdamux): review as a task kind — reviewer child task, review.verdict event, tiered by diff class"
status: done
priority: P2
updated: 2026-12-20
github_issue: 750
blocked_by: [724, 725, 677]
---

## Goal

Review runs as a child task of the PR; its verdict is an event; the diff class (50 lines or risk paths) decides whether it runs. Slice 1 of epic #681 (row 13, risk M).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 1]] · brief: first comment of the issue

## Acceptance

- [ ] Approved, changes_requested then approved, and changes_requested twice end done, done after one fix hop, and blocked `review: changes_requested`, with `review.verdict` events.
- [ ] A 12-line docs diff skips the independent reviewer; a 60-line diff and a one-line `cdamux/crates` diff run it.
- [ ] Every `review.verdict` carries the PR head `sha`; a verdict for an older sha is stale and counts as missing.
- [ ] A missing or stale verdict yields an `error` verdict: blocked, no fix hop (#785 replaces the old rule "no verdict = changes_requested"; update the #750 brief to match).
- [ ] The reviewer runs at tier `medium` unless a parent set `ORCH_TIER` (ADR-024 §4).
- [ ] A missing template blocks (fail closed); `bash scripts/verify.sh` green.
