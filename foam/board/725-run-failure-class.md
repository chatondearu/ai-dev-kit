---
title: "feat(cdamux): failure class drives the run loop (infra stop, quality one retry, hostlab blocked)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 725
blocked_by: [724]
---

## Goal

The run loop acts on the failure class; every agent exit carries `agent.exit.class`. Slice 6 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 6]] · brief: the issue body

## Acceptance

- [ ] Table test maps (agent rc, marker, verify class `product|hostlab`) to loop rc and class like bash.
- [ ] Crashed agent: `infra`, rc 4, one attempt; red product verify: one retry then stop; verify class `hostlab`: blocked, rc 5.
- [ ] No grounding-verifier handling here: it is epic #681 (audit §7 row 14).
- [ ] `bash scripts/verify.sh` green.
