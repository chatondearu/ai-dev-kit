---
title: "feat(cdamux): native rich app on top of the cdamux core (later)"
status: backlog
priority: P2
updated: 2026-12-07
---

## Goal

Later: a native Rust desktop app that is a **client** of the cdamux core, for
what a terminal does badly — rich table formatting, passing images and other
content (files, screenshots) to agents, and similar.

Horizon: **later**, lowest priority (owner asked for `later` / P3; the board
schema allows only `backlog` and `P0`–`P2`, ADR-016, so this card uses
`backlog` / `P2` to stay visible to board readers).

## Why

Owner direction 2026-12-07: the Fleet TUI stays useful but non-essential and
gets simpler ([[fleet-ui-simplify]]); richer interaction belongs to a separate
app rather than to more TUI code.

## Constraint

- **Core unchanged, app is a client.** Same daemon and API as today
  (`/v1/sessions`, `/v1/sessions/<id>/pane`, `/v1/sessions/<id>/send`,
  `/v1/orch-graph`, `/v1/orch-runs`, `GET /v1/board`, `X-Cdamux-Token`).
  Sessions, workers, msg, orch and the board snapshot keep their models.
- A capability the API lacks (for example sending a file to an agent) is an
  additive API change with its own ADR, not a fork of the core.

## Acceptance

- [ ] Intent only. No design until the owner picks this up (then: PRD via `cda-prd`)

## Notes

Refs: ADR-004 (cdamux), ADR-021 (board projection), ADR-022 (TUI scope, proposed).
