---
title: "feat(cdamux): human turns stay human — digest line on the owner's prompt, Stop hand-over only for due ask/error (ADR-023 slice 2)"
status: in-review
priority: P1
updated: 2026-12-07
---

## Goal

The hooks tell a wake turn from a human turn and stop injecting inbox bodies
into the owner's own prompts:

- `status.js` records `turn_kind` at prompt submit: `wake` when the prompt is
  `📨 N`, `say` when it starts with `[<label>]` from the say queue, else
  `human`.
- `UserPromptSubmit`: bodies only for `wake`; otherwise one digest line
  (`inbox: <n> unread — <k> ask (<ids>), <k> error, <k> done, <k> report`),
  acks nothing.
- `Stop`: for `human` / `say` turns hand over only due `ask` / `error`;
  `done` / `report` wait for the waker. `wake` turns unchanged (3 blocks max).

Decision: [[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] rules
2–3 (owner GO 2026-12-07, card [[orch-v2-decision]] lines 3.1 and 4.1). Study:
[[../research/orchestration-v2|orchestration-v2]] § 5 slice 2, § 6.3 F1 / F3 /
F6 / F7 / F13. Size S. Ships alone: the hook builds the digest line from its
direct read of the unread inbox (`ledger.js` `digestLine`); `cdamux msg read
--digest` prints body previews, not this line. [[orch-cdamux-digest]] may reuse
its counts later.

## Acceptance

- [x] `hooks/test.sh`: human prompt with unread `done` → one digest line,
      inbox unacked (F1: cursor unchanged)
- [x] `hooks/test.sh`: human prompt with a due `ask` → bodies of the ask at
      Stop; wake prompt → bodies as today
- [x] F3: digest then wake → each body appears once in the transcript, cursor
      advanced once
- [x] F6: human turn with only held `done` / `report` → Stop lets the turn end,
      `handover_held` logged; wake turn unchanged
- [x] F7 / F13: digest format test (counts by kind, due ask ids); `ask` /
      `error` are never held by this slice
- [x] Skill `cda-orchestrator` Delivery section updated; ADR-018 §4 ("a prompt
      always takes the whole unread inbox") marked amended by ADR-023
- [x] `bash scripts/verify.sh` green

## Notes

- PR: [#494](https://github.com/chatondearu/ai-dev-kit/pull/494)

- Non-Claude clients keep the `📨 N — cdamux msg read --ack` line (ADR-018
  GO 6); rules 2–3 do not apply to them.
- Stop after a `human` / `say` turn holds only when every unread line is
  `done` / `report`. `answer` / `relay` count as urgent like `ask` / `error`
  (ADR-018 wake policy: at once), so a worker's mid-turn answer is still handed
  over at its turn end. Any urgent line hands over the whole inbox (one cursor).
- A record with no `turn_kind` (older hooks) keeps the ADR-018 behaviour.
