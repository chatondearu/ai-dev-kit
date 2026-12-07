---
title: "feat(cdamux): codex sub-agents in the sub-agent ledger"
status: backlog
priority: P3
updated: 2026-12-07
---

## Goal

Codex `SubagentStart` / `SubagentStop` append ledger lines (`docs/subagents.md`) like the
Claude, Cursor and opencode adapters.

## Evidence

- Codex documents both events (learn.chatgpt.com/docs/hooks.md); `wire_codex` does not
  wire them and no adapter maps their payload. The payload fields are not documented in
  detail: record one live before writing the adapter.

## Acceptance

- [ ] Live payload recorded; adapter (or `claude-subagent.js` reuse) + `test.sh` case
- [ ] `wire_codex` / unwire cover the two events
