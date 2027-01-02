---
title: "experiment(cdamux): a readable read-only view on the current contract (3 days)"
status: ready
priority: P0
updated: 2027-01-02
---

## Goal

Prove or kill in 3 days: "what is missing is a readable view on the current contract, not
another orchestrator". **This week** (week of 2027-01-02).

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 0 ·
[study](../research/t3code-vs-cdamux-2027-01.html), section "La plus petite expérience".

## Acceptance

- [ ] Day 0 (maintainer): the 5 moments where the terminal got in the way are written down
- [ ] Day 1: a throwaway page, **kept out of the repo**, reads only `cdamux events`,
      `cdamux orch ls` and `cdamux proj tasks` and shows: to answer, running, ready to
      merge. Replies stay in the terminal. The missing data is listed
- [ ] Day 2 (maintainer): one real batch is worked with the page; returns to tmux are
      counted, with the reason
- [ ] Day 3 (maintainer): control run of T3 Code on a repo with no secret, supervised
      mode, telemetry off, its own config dir, scored on the same 5 points
- [ ] `foam/research/` holds the findings and the verdict: holds, or falls and why
