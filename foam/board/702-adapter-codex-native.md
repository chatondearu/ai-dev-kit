---
title: "feat(cdamux): native Codex adapter, exec --json parse, token cost and stacked sandbox flags"
status: done
priority: P2
updated: 2026-12-20
github_issue: 702
blocked_by: [699, 697]
---

## Goal

Native Codex adapter: `exec --json` parse, token usage turned into estimated cost, native sandbox flags stacked. Slice 7 of epic #678.

Plan: [[../archive/plans/PLAN-678-agent-adapter-acp|PLAN-678 § Slice 7]] · fast lane brief: the issue comment

## Acceptance

- [x] The Codex fixture yields the expected events and one token `usage` with an estimated `amount`.
- [x] `turn.failed` yields `agent.exit` with a failure class.
- [x] Spawn command carries Codex's own flags inside the cdamux sandbox (golden in `sandbox_guard_escapes_fail_for_every_client`: `-a never … --sandbox danger-full-access`); `bash scripts/verify.sh` green.

## Scope decisions (review of #702)

- `--sandbox workspace-write` stays off the launch line until the nesting live check (#741): Codex's Seatbelt cannot nest inside the cdamux one, so the outer profile is the boundary and the line keeps `danger-full-access`.
- `resume` stays `codex resume <id>` (golden in `adapter::tests`): workers are interactive panes, and `exec resume` is the headless form, which the `exec --json` stream parser does not drive.
