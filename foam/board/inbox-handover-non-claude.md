---
title: "feat(cdamux): inbox hand-over for opencode, antigravity and codex"
status: backlog
priority: P2
updated: 2026-12-07
---

## Goal

Unread messages reach a non-Claude agent through its own hooks (not only the typed wake
line), like the Claude `Stop` block / prompt injection (ADR-018).

## Evidence (`cdamux/docs/client-parity.md` § Delivery)

- opencode: plugin writes status only, no `turn`, no digest. Candidate: v1
  `experimental.chat.system.transform` (kiss.mjs uses it) or v2 `ctx.session.hook("prompt")`.
- Antigravity: `status.js` skips the digest for agy (`!antigravity`). Candidate:
  `PreInvocation` `injectSteps.systemMessage` (the kiss hook already injects that way);
  `Stop` `decision: "continue"` could keep the turn going like Claude's block.
- Codex: `status.js` writes `hookSpecificOutput.additionalContext` on `Stop`; the Codex
  docs list `stop_hook_active` / `last_assistant_message` but do not document that output
  on `Stop` — verify on a live Codex, else use a `decision: "block"` reason.

## Acceptance

- [ ] One test per client in `cdamux/hooks/test.sh`
- [ ] Each verified once against the live client (payload recorded)
