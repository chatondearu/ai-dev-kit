---
title: "feat(cdamux): worker stuck detector — repeated tool calls or unchanged pane tail → one error to the parent (decision 6b)"
status: in-review
priority: P2
updated: 2026-12-07
blocked_by: [orch-presence-wake, orch-human-turn-digest, orch-cdamux-digest]
---

## Goal

The waker (or `state tick`) sends one `error` line to a worker's parent when
the worker looks stuck while `working`: N identical consecutive tool calls
(from the hook log) or a pane tail unchanged for M minutes while `turn` is
`running`. One line per episode; the sticky status is not changed. Thresholds
live in `[orchestrator]` config (`stuck_repeat_calls`, `stuck_quiet_mins`),
because fixed thresholds misfire on intentional polling.

Why: a worker looping with output looks `working`; the 15 min blocked reminder
and `reap` only catch `blocked` and dead panes. Documented failures: edit
loops are 23.4 % of SWE-agent failures; "step repetition" is 15.7 % of
multi-agent failures (MAST); OpenHands' stuck detector had to make its
thresholds configurable after a false positive on an instructed 5 min poll.
Owner GO 2026-12-07, card [[orch-v2-decision]] line 6.1. Study:
[[../research/orchestration-v2|orchestration-v2]] § 6.3 F9. Size S.

PR: [#497](https://github.com/chatondearu/ai-dev-kit/pull/497)

## Acceptance

- [x] Unit test: hook log with N identical consecutive tool calls → one `error`
      line to the parent, none on the next tick while the episode continues
- [x] Unit test: pane tail unchanged for M minutes with `turn: running` → one
      `error`; a changing tail resets the clock
- [x] Thresholds read from config and env; a value of `0` disables the rule
- [x] `cdamux/docs/architecture.md` lists the rule next to the 15 min reminder
      (ADR-011) and the ADR-020 watchdog
- [ ] `bash scripts/verify.sh` green (cargo and hook tests green; 4 pre-existing
      `cda-dev` test failures on macOS `chmod --`, outside this card, listed in #497)
