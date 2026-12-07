---
title: "feat(cdamux): antigravity tool calls feed the stuck detector"
status: backlog
priority: P2
updated: 2026-12-07
---

## Goal

An antigravity worker's tool calls leave `tool` lines in the hook log (ADR-023 guard 6b),
like Claude / Codex `PreToolUse`, Cursor `postToolUse` and opencode `tool.execute.before`.

## Evidence

- agy documents `PreToolUse` / `PostToolUse` named-hook events with `{matcher, hooks:[…]}`
  and a camelCase payload `toolCall.{id,name,args}` (antigravity.google/docs/hooks.md).
- Not wired in this audit's PR: the docs do not say what an empty output or exit 0 means
  for `PreToolUse`, and answering `decision: "allow"` may auto-approve a call the user's
  permissions would ask for. `PostToolUse` output is undocumented too.

## Acceptance

- [ ] Verify on a live `agy` which output is a no-op on `PostToolUse` (preferred) or
  `PreToolUse`
- [ ] `wire_antigravity` adds it; `status.js` reads `toolCall.name/args`; tests in
  `test-wire.sh` and `test.sh`
