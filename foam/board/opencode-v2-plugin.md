---
title: "fix(cdamux,kiss): opencode v2 plugin API"
status: backlog
priority: P2
updated: 2026-12-07
---

## Goal

The cdamux opencode plugin and `kiss.mjs` keep working on opencode v2 (2.4.x).

## Evidence

- opencode v2 docs (opencode.ai/docs/build/plugins/server/) define plugins with
  `Plugin.define({id, setup(ctx)})`, `ctx.tool.hook("execute.before")`,
  `ctx.event.subscribe()`; permissions became a `permissions` array (`bash` → `shell`).
- `cdamux/hooks/opencode-subagent.js` (event map + `tool.execute.before`) and
  `skills/quality/cda-kiss/opencode/kiss.mjs` use the v1 shape. Whether v2 still loads
  v1 plugins is not documented.

## Acceptance

- [ ] Check which opencode version the operator runs and whether v1 plugins still load
- [ ] Either both shapes exported, or v2 only with a minimum version noted
