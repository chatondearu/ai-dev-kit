---
title: "feat(cdamux): agent_reply feed item and say to workers and agents"
status: done
priority: P2
updated: 2026-12-31
---

## Goal

A chat front end can read what a worker or agent last said and answer it as the human
(ADR-011 amendment 2026-12-31).

## Acceptance

- [x] Turn end of a `worker` / `agent` writes `agent_reply` with the tail, cut on a character
      boundary; orchestrator history is not shortened.
- [x] `cdamux say` and the turn-end drain take both roles; agent callers are refused.
- [x] No mid-turn text.
