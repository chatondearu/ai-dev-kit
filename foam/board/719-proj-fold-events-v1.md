---
title: "feat(cdamux): proj fold + snapshot, events --v1 view (PLAN-673 follow-up)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 719
blocked_by: []
---

## Goal

Make the event log readable: fold it into a snapshot, rebuild the caches from it, and keep the v1 feed working. ADR-027 decisions 2, 3 and 6.

Plan: [[../archive/plans/PLAN-673-event-log-v2|PLAN-673]] (open tasks) · brief: the issue body

## Acceptance

- [ ] `cdamux proj` rebuilds `agents/`, `inbox/`, `runs/` from an empty cache and matches the golden fixtures.
- [ ] `cdamux events --v1` output matches the v1 fixtures.
- [ ] A cursor reader sees every seq across segment sealing (test).
- [ ] Append latency does not grow with `idem.jsonl` size (test or bound).
- [ ] `bash scripts/verify.sh` green.
