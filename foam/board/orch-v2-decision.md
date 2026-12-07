---
title: "decide(orch): v2 redesign or targeted v1 fixes for orchestrator ↔ worker coordination"
status: done
priority: P1
updated: 2026-12-07
---

## Decision (owner, 2026-12-07)

Lines 1–6, all first options: **1.1** option A · **2.1** tmux `client_activity`
presence hold, 30 s · **3.1** one digest line on human prompts · **4.1** Stop
hand-over after a human turn only for due `ask` / `error` · **5.1** `cdamux
digest` · **6.1** two backlog cards. ADR-023 accepted. Cards:
[[orch-presence-wake]] (slice 1, ready), [[orch-human-turn-digest]] (slice 2),
[[orch-cdamux-digest]] (slice 3), [[orch-inbox-sender-bound]] (6a),
[[worker-stuck-detector]] (6b).

## Goal

The owner decides whether the orchestration system (cdamux core, `orch.sh`,
msg / wake) gets a v2 redesign (shared board, orchestrator pulls) or targeted
fixes to v1. Study: [[../research/orchestration-v2|foam/research/orchestration-v2]].
Decision: [[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] (accepted 2026-12-07).

## Decision to take (pick one number per line)

1. **Shape** — which option?
   1. **A (recommended)**: v1 + three targeted fixes (presence-aware wake, human
      prompt carries a digest line not bodies, `cdamux digest`). Size S each.
   2. B: v1.5 hybrid — A plus `done` / `report` become agent-record state, no
      inbox line (messages only for ask / error / answer / relay). Size M.
   3. C: v2 — board / blackboard as the coordination medium, reconcile loop in
      cdamuxd, orchestrator pulls on a schedule. Size L; rejected by the study.
2. **Presence signal** — hold the wake line while a human is active on the
   orchestrator pane?
   1. **tmux `client_activity` (recommended)**: keystrokes of an attached client
      in the last `wake_presence_secs` (default 30 s) hold the wake. Closes the
      practical side of #402 (no draft detection needed).
   2. Keep the 60 s pane-quiet rule only (status quo).
3. **Human prompts** — what rides on the owner's own prompt?
   1. **One digest line (recommended)**: counts by kind, due asks with ids, no
      bodies. Bodies arrive on the next wake line or on `cdamux msg read --ack`.
   2. Status quo: the whole unread inbox, due or not (ADR-018 §4).
4. **Stop-hook hand-over after a human turn** (the "second chunk" the owner sees
   after a reply)?
   1. **Only when an `ask` / `error` is due (recommended)**; `done` and `report`
      wait for the waker.
   2. Status quo: every due line continues the turn (3 blocks at most).
5. **`cdamux digest`** — one ≤ 1 KB read for the orchestrator (live workers:
   status, age, last message kind, PR state; unread counts; due asks)?
   1. **Yes (recommended)**: replaces `worker ls` + board refresh in Status turns
      and feeds the prompt digest line.
   2. No: keep `worker ls`, `msg read`, `board refresh` separate.
6. **Guards outside the three slices** — the failure pass (study § 6) found two
   documented failure modes no slice covers: peer ping-pong with no per-sender
   bound (Claude Code cross-session, AutoGen loops) and a worker looping with
   output that looks `working` (SWE-agent edit loops, OpenHands stuck detector).
   1. **Two backlog cards (recommended)**: 6a per-sender inbox bound (drop
      identical consecutive lines, cap unacked lines per sender, `refused`);
      6b worker stuck detector (N identical tool calls or unchanged pane tail
      → one `error` to the parent; thresholds in config). Size S each, after
      slices 1–3.
   2. Fold 6a into slice 3 and 6b into a later ADR-020 amendment.
   3. Drop: accept the gap, rely on the 15 min reminder and `reap`.

## Acceptance

- [x] Owner answers lines 1–6 (relay 2026-12-07: 1 1 1 1 1 1)
- [x] If A: ADR-023 accepted (or amended), slices 1–3 become cards with the
      acceptance criteria of the study § Recommendation, including the guard
      tests F1–F7, F10, F13 of study § 6.3
- [x] If 6.1: cards `orch-inbox-sender-bound` and `worker-stuck-detector`
      created in backlog, linked to study § 6.3 F8 / F9
- [ ] ~~If B or C: the study's "what breaks" list becomes an explore map first
      (`cda-explore`), not a PR~~ (not taken)

## Notes

- Standing preference (intake 2026-11-13, map #273): no full msg-transport
  redesign. Option C contradicts it; A and B do not.
- Failure pass (2026-12-07, PR supersedes #490): every external source of the
  study is now read from its primary page (no "U" left; three corrections,
  none changing the recommendation). Option A repeats no documented failure;
  C repeats the hot-loop and control-bottleneck failures by construction; B
  risks state shape drift during migration (study § 6.1).
- Interaction with PR #489 (`fleet-ui-simplify`, ADR-022 proposed): none in
  code; the Board side tab (`orch:<id>` scope) stays the per-orchestrator work
  view. ADR number 022 is taken by that PR, hence 023 here.
- Deferred and untouched: `worker spawn --ephemeral`, acks with no model turn
  (card `orch-token-leftover`).
