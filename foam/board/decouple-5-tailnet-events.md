---
title: "feat(cdamux): the event feed over the tailnet API"
status: backlog
priority: P1
updated: 2027-01-02
blocked_by: [decouple-0-view-experiment]
---

## Goal

A client on the tailnet follows the feed with a cursor, as `cdamux events` does locally.

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 5

## Acceptance

- [ ] Same items and cursor rules as [events.md](../../cdamux/docs/events.md), including a
      refused cursor
- [ ] Token required, same request rules as the other `/v1/*` routes
- [ ] The data the experiment found missing is added or carded
- [ ] [tailnet-api.md](../../cdamux/docs/tailnet-api.md) updated; verify green
