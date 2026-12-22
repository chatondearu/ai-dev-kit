---
title: "refactor(cdamux): remove the Foam, Board and Review tabs, clickable tab strip (UI redesign slice 1)"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1006
blocked_by: [cdamux-release-cadence]
---

## Goal

The side panel keeps Preview and Orch graph, with a clickable strip. ADR-034 records why the other tabs go.

Plan: [[../plans/PLAN-1005-cdamux-tui-redesign]] § Slice 1 · brief: issue body

## Acceptance

- [ ] `Tab` and a click switch between Preview and Orch graph; no Foam, Board or Review tab, key or help row is left.
- [ ] The Preview chrome shows PR number, state and title, and the issue, as links; `Ctrl+R` opens the hunk review.
- [ ] `cdamux board` and `GET /v1/board` tests pass unchanged.
- [ ] ADR-034 accepted; ADR-012, ADR-021, ADR-022 and the index point to it.
- [ ] Snapshots at three sizes; `bash scripts/verify.sh` green.
