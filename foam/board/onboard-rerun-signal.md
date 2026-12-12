---
title: "feat(cda-hook): session-start line when kit or cdamux changed since onboarding"
status: ready
priority: P2
updated: 2026-12-12
blocked_by: [onboard-audit]
---

## Goal

At session start, `cda-hook kiss` adds one line when the project's `.cda/onboard.json`
records a kit rev or cdamux version other than the installed one: rerun
`cda-onboard audit`.

PRD: [[../../prd/PRD-cda-onboard|PRD cda-onboard]] · Plan: [[../../plans/PLAN-onboard-rerun-signal|PLAN]]

## Acceptance

- [ ] Same rev and version → no output added (test)
- [ ] Different kit rev or cdamux version → exactly one line naming the date of the last
      audit and `cda-onboard audit` (test)
- [ ] No `.cda/onboard.json`, unreadable or malformed file → no output, exit unchanged
      (fail-open, test)
- [ ] No subprocess spawned; local files only
- [ ] Works for every client the kiss `activate` hook serves (Claude, Cursor, Grok,
      Antigravity); output shape per client unchanged
- [ ] `cargo test -p cda-hook` and `bash scripts/verify.sh` green
