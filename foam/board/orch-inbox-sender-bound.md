---
title: "feat(cdamux): per-sender inbox bound — drop identical repeats, cap unacked lines per sender (decision 6a)"
status: in-review
priority: P2
updated: 2026-12-07
blocked_by: [orch-presence-wake, orch-human-turn-digest, orch-cdamux-digest]
---

## Goal

`msg send` refuses a line that repeats the sender's previous unacked line to
the same recipient (same kind and text), and refuses once a sender has more
than N unacked lines in one inbox (N in `[orchestrator]`, default to decide
at implementation; Claude Code queues at most 50). The refusal is reported as
`refused` on stdout and in the hook log; nothing is dropped silently.

Why: a worker and its orchestrator exchanging `ask` / `answer` / `relay` have
no bound today. Documented failures: Claude Code cross-session "two sessions
… can exchange thousands of messages without a prompt from you"; AutoGen
"gratitude loop". Owner GO 2026-12-07, card [[orch-v2-decision]] line 6.1.
Study: [[../research/orchestration-v2|orchestration-v2]] § 6.3 F8. Size S.

## Acceptance

PR: [#496](https://github.com/chatondearu/ai-dev-kit/pull/496) (N = 20,
`[orchestrator].sender_max_unread`).

- [x] Unit test: identical consecutive line from one sender → `refused`, inbox
      unchanged, exit code non-zero
- [x] Unit test: N + 1 unacked lines from one sender → `refused`; after the
      recipient acks, sends resume
- [x] `ask` / `error` are never refused by the dedupe rule when their text
      differs; the cap applies to every kind — amended on #496 review: the cap
      never refuses `ask` / `error` nor a line to the sender's own inbox (orch.sh
      heartbeats would otherwise make its once-only run-end line refused)
- [x] `cdamux/docs/events.md` and the worker preamble mention `refused`
- [ ] `bash scripts/verify.sh` green — cdamux / hooks / foam steps green;
      four `skills/core/cda-dev` script tests red before this change (see PR)
