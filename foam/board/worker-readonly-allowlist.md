---
title: "fix(cdamux): workers run read-only commands unattended (allowlist audit)"
status: ready
priority: P1
updated: 2026-12-11
blocked_by: [534, worker-flow-parity]
---

## Goal

A default worker reads the repo and GitHub state with no denial, edits a PR body by
number, and its prompts tell `gh pr create` to pass `--head <own>`, without letting any
new command write or run another program.

Plan: [[../../plans/PLAN-worker-readonly-allowlist|PLAN]] · PRD: [[../../prd/PRD-worker-readonly-allowlist|PRD]]

## Dependency

Lands **after PR #542** (card 534, another session), which deletes both
`worker-push-guard.mjs` copies: write the rules in
`cdamux/crates/cda-hook/src/push_guard.rs`. If #542 is closed unmerged, drop the blocker
and change both JS copies instead.

**Round 2 (2026-12-11):** also lands after [[worker-flow-parity]] (same guard, templates and
prompts). That card delivers `Bash(gh run view *)` (drop it from this plan) and, by
maintainer decision, replaces K6: `--body-file` is also accepted under `/tmp` and
`$CDAMUX_HOME`. Pipes and compound reads stay here.

**Comment required:** before coding, post on #534 that this card edits `push_guard.rs` and
its fixtures. The worker allowlist has no `gh issue comment` rule, so the orchestrator or
the maintainer posts it.

## Audit cases from the planning run (2026-12-10)

Both are read-only and were denied to the worker that planned this card. Both must be
allowed by this card.

1. `cat cdamux/config/worker-push-guard.mjs`
   Guard: "a push must be one plain line" (the file name holds the word).
2. `grep -ohiE ".{0,140}(don.t ask mode|dontAsk|guard:|permission denied|was denied|denied:|refusé).{0,160}" <events.1.jsonl> <events.jsonl>`
   Claude Code: "Permission to use Bash has been denied because Claude Code is running in
   don't ask mode". Cause not verified (suspect: the `{0,140}` braces).

The full audit is in the PRD.

## Acceptance

- [ ] Every command classified "allow" in the PRD runs; every "keep refused" case is
      still refused, one test each
- [ ] `gh pr edit <n> --body-file <file>` runs; any other flag with a number is refused
- [ ] Both worker prompts show `gh pr create --head <own branch>`
- [ ] ADR-019 amendment and docs updated; `bash scripts/verify.sh` green
