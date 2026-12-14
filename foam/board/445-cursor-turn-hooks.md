---
title: "feat(cdamux): wire Cursor pre-execution hooks so turn is reliable"
status: done
priority: P1
updated: 2026-12-03
github_issue: 445
---

## Goal

Wire Cursor pre-execution and lifecycle hooks so `turn` is `running` on prompt and permission-like events, `ended` on a turn-ending `stop`, `exited` on `sessionEnd`.

## Acceptance

- [x] `beforeSubmitPrompt` → `turn=running`
- [x] Turn-ending `stop` → `turn=ended`
- [x] Followup `stop` keeps `turn=running`
- [x] `bash cdamux/hooks/test.sh` green

PR: https://github.com/chatondearu/ai-dev-kit/pull/446

## Follow-up (2026-12-14)

`cdamux worker ls` still printed `-` for a live Cursor/Grok worker.
[[cursor-grok-worker-parity]] item 1. This card stays done.
