---
title: "feat(cdamux): say and answer over the tailnet API"
status: backlog
priority: P1
updated: 2027-01-02
blocked_by: [decouple-5-tailnet-events]
---

## Goal

A client on the tailnet prompts an agent and answers an ask with the rules of `say` and
`msg answer`, not by typing into a pane.

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 6

## Acceptance

- [ ] Same outcomes and refusals as [say.md](../../cdamux/docs/say.md)
- [ ] An `elevate` ask cannot be answered over the network
- [ ] [tailnet-api.md](../../cdamux/docs/tailnet-api.md) updated; verify green
