---
title: "epic(cdamux): client-agnostic effect-based worker sandbox, text guard off"
status: backlog
priority: P1
updated: 2026-12-18
github_issue: 674
blocked_by: [685, 686, 687, 688, 689]
---

## Goal

Epic. Every client runs inside the same cdamux sandbox; the command-text guard and `--unguarded` are removed. Split into slices #685–#689 on 2026-12-18; this card closes when #689 merges.

Plan: [[../plans/PLAN-674-effect-based-boundary|PLAN-674]] · PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · ADR-028 · related #667, #615

## Acceptance

- [ ] Slices #685, #686, #687, #688, #689 merged (cards: [[685-boundary-plan-seatbelt]], [[686-boundary-bwrap-linux]], [[687-boundary-native-client-flags]], [[688-boundary-default-flip-delete-guard]], [[689-boundary-docs-adr-019-superseded]]).
- [ ] Cursor, opencode and Antigravity workers run sandboxed without `--unguarded`.
- [ ] Read-only commands (`grep` with backticks, `sed` chains, `git log`) are not refused.
- [ ] A write outside the worktree or a network call outside the broker fails at the sandbox, for each client.
