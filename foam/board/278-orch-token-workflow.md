---
title: "feat(cdamux): orchestrator token workflow (wake policy, reap, tiers, fresh restart)"
status: in-review
priority: P1
updated: 2026-12-07
github_issue: 278
---

## Goal

A long-lived orchestrator stops paying a full-history turn for traffic nobody has to
answer: fewer wakes, cheaper workers, finished sessions killed, a conversation that can
be rotated without losing the orchestrator. Owner GO 2026-12-07 on the seven
recommendations of the orch-token-workflow report; decision issue #278, map #273.

## Acceptance

- [x] GO 1 wake policy per kind (`ask` / `error` at once, `done` coalesced 5 min,
  `report` never alone, 30 min ceiling; `cdamux msg due`): ADR-018 amendment.
- [x] GO 2 `cdamux restart <orchestrator> --fresh [--handoff]`: ADR-009 amendment.
- [x] GO 3 `--tier` / `--model` on `worker spawn` and `orch new`, kept by restore:
  ADR-010 amendment.
- [x] GO 4 the orchestrator merges with `merge-lock.sh` when the maintainer names the
  PR; no merge worker: ADR-016 amendment, skills `cda-orchestrator` and `cda-dev`.
- [x] GO 5 kill duties + `cdamux worker reap`; `worker ls` lists live workers with
  their status (`--all` for the rest): ADR-011 amendment.
- [x] GO 6 no Cursor `additional_context` for inbox bodies: ADR-018 amendment.
- [x] GO 7 no journal line for `report` or a worker's `done`; one digest per batch in
  the skill: ADR-018 amendment, `cdamux/docs/events.md`.
- [x] Skill `cda-orchestrator`: spec template without `report`, turn budgets, two review
  rounds at most, kill table, wake-of-`done` rule; worker preamble without a progress row.

Not done: `worker spawn --ephemeral`; acks with no model turn (follow-up).
