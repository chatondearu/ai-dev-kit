---
title: "feat(cdamux): presence-aware paste — hold the wake line while a human types (ADR-023 slice 1)"
status: in-review
priority: P1
updated: 2026-12-07
---

## Goal

`wake_plan`, `say` and the turn-end `drainSay` hold any typed paste while a
tmux client attached to the host session had a keystroke in the last
`wake_presence_secs` (default 30; `[orchestrator].wake_presence_secs`, env
`CDAMUX_WAKE_PRESENCE_SECS`). Source: newest `client_activity` of
`tmux list-clients -t <session>`. No attached client, or a client quiet longer
than that, keeps today's rule (60 s pane quiet, ADR-018 §4).

Decision: [[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] rule 1
(owner GO 2026-12-07, card [[orch-v2-decision]] line 2.1). Study:
[[../research/orchestration-v2|orchestration-v2]] § 5 slice 1, § 6.3 F2 / F5.
Size S (~1 day with tests). Ships alone.

PR: [#493](https://github.com/chatondearu/ai-dev-kit/pull/493)

## Acceptance

- [x] `wake_plan` truth table rows for presence: keystroke younger than the
      window → `After(presence)`; older or no client → unchanged plan
- [x] F5: `delivery_tmux` with a fake attached client sending keys → no paste
      until 30 s after the last key; a session with no client behaves as today
- [x] F2: with continuous keystrokes a due `ask` is never pasted; once
      keystrokes stop the wake fires within presence + quiet, never later
- [x] Same check in `say` (immediate paste) and `drainSay`
- [x] `cdamux/docs/architecture.md` and ADR-018 cross-reference ADR-023 rule 1
- [ ] `bash scripts/verify.sh` green

## Notes

- Closes the practical side of #402 for the orchestrator pane: presence
  replaces draft detection (ghost text makes the pane capture unreliable).
  #402 stays open only for worker panes.
- No code overlap with [[fleet-ui-simplify]] (`msg.rs`, `say.rs`, `tmux.rs`
  only).
