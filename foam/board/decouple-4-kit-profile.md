---
title: "refactor(cdamux): a host kit profile replaces compiled-in kit paths"
status: backlog
priority: P1
updated: 2027-01-02
blocked_by: [decouple-2-cdamux-skills]
---

## Goal

Prompt paths, review skill, board script, allowed forms and tiers come from one profile of
the host config, with ai-dev-kit as the default.

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 4. Coupling points: table of the
[study](../research/t3code-vs-cdamux-2027-01.html), section 3.

## Acceptance

- [ ] Each coupling point of the table reads the profile, or is listed as staying
- [ ] A worktree cannot set or change the profile; a test proves it for the push guard
- [ ] With no profile configured, behaviour is unchanged
- [ ] `bash scripts/verify.sh` green
