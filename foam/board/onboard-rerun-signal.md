---
title: "feat(cda-hook): session-start line when kit or cdamux changed since onboarding"
status: ready
priority: P2
updated: 2026-12-23
blocked_by: [onboard-audit]
---

**Triage 2026-12-23 — valid, unblocked.** `audit.sh` writes `kit_rev` and
`cdamux_version`; nothing in `cdamux/crates` reads `onboard.json`.

## Goal

At session start, `cda-hook kiss` adds one line when the project's `.cda/onboard.json`
records a kit rev or cdamux version other than the installed one: rerun
`cda-onboard audit`.

PRD: [[../prd/PRD-cda-onboard|PRD cda-onboard]] · Plan: [[../plans/PLAN-onboard-rerun-signal|PLAN]]

## Acceptance

- [ ] Same rev and version → no output added (test)
- [ ] Different kit rev or cdamux version → exactly one line naming the date of the last
      audit and `cda-onboard audit` (test)
- [ ] In a git repo with no `.cda/onboard.json` → one line suggesting `cda-onboard audit`
      (maintainer decision, PR #592); outside a git repo → nothing (test)
- [ ] Unreadable or malformed file → no output, exit unchanged (fail-open, test)
- [ ] `kit_rev` compared with the Nix store path of the installed kit; "differs" is enough
- [ ] No subprocess spawned; local files only
- [ ] Works for every client the kiss `activate` hook serves (Claude, Cursor, Grok,
      Antigravity); output shape per client unchanged
- [ ] `cargo test -p cda-hook` and `bash scripts/verify.sh` green
