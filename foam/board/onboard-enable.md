---
title: "feat(skills): cda-onboard enable <module> — idempotent, reversible recipes"
status: ready
priority: P2
updated: 2026-12-23
blocked_by: [onboard-audit]
---

**Triage 2026-12-23 — valid, unblocked.** `onboard-audit` is done;
`skills/core/cda-onboard/SKILL.md` still says `enable` is not available and there is no
recipe file.

## Goal

`cda-onboard enable <module>` switches one optional module on for a project with a recipe
that states what it changes and how to undo it, and is a no-op the second time.

PRD: [[../prd/PRD-cda-onboard|PRD cda-onboard]] · Plan: [[../plans/PLAN-onboard-enable|PLAN]]

## Modules (one recipe file each)

- `graphify` — wire / opt in only. ADR-001 and ADR-008: the kit never installs graphify;
  the host or `cda.aitools.graphify` owns it. Missing binary → report and stop.
- `playwright` (+ `cda-design-loop`) — the eyes backend of the design loop.
- `cda-prototype`
- `cda-floorplan`
- `cda-context7`

## Acceptance

- [ ] Five recipe files, each with sections: prerequisites, changes (files touched, per
      client), undo, idempotence check
- [ ] Running `enable <module>` twice leaves the tree unchanged after the first run (test
      per recipe on a temp project)
- [ ] `graphify` recipe installs nothing; with graphify absent it reports and exits non-zero
- [ ] A client without a row in the per-client table is reported `unsupported`, not guessed
- [ ] `.cda/onboard.json` `modules` updated on enable
- [ ] When the module needs a worker command, the recipe proposes the `allow` entry through
      the audit's Q2a path (never writes it from a worker)
- [ ] `bash scripts/verify.sh` green
