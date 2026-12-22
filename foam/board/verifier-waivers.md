---
title: "fix(orch): verifier accepts known conditional skips, maintainer waivers and a missing browser"
status: ready
priority: P1
updated: 2026-12-23
blocked_by: [worker-flow-parity, orch-foam-card-brief]
---

**Triage 2026-12-23 — valid, unblocked.** `skills/core/cda-dev/prompts/verifier.md` still
fails every added `.skip(`; no waiver file exists in `cdamux/crates`. The plan targets
`lib/graph.sh` and `orch.sh` (now a shim): retarget to `cdamux-core` (`grounding.rs`,
`run_issue_host.rs`) before coding.

## Goal

The verifier stops failing on a conditional skip the repo already uses or on a missing
browser, and the maintainer can waive the rest with a file.

Plan: [[../plans/PLAN-verifier-waivers-skip-design|PLAN]] · PRD: [[../prd/PRD-worker-flow-round-2|PRD]]

## Evidence (2026-12-13)

A consumer project uses a conditional target guard `test.skip(cond, 'reason')`.
The mechanical `\.skip(` rule has no exception for that form, so the grounding
verifier fails a skip the project already uses. The acceptance below is that
exception. Other pr-fix gaps from the same run, not this rule:
[[orch-prfix-and-guard-gaps]] item 3.

## Acceptance

- [ ] The `.skip(` rule applies to test files only
- [ ] `test.skip(<cond>, '<reason>')` with a condition already on the default branch passes,
      citing the line; a hard skip or new condition fails without a waiver file
- [ ] A waiver file under `$CDAMUX_HOME/waivers/` is read and quoted in the verdict
- [ ] No browser: no FAIL, and the PR body says the design loop did not run
- [ ] `bash scripts/verify.sh` green
