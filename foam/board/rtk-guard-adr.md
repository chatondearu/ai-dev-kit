---
title: "feat(cda-hook): judge rtk-wrapped commands like the wrapped command (ADR-019 amendment)"
status: ready
priority: P1
updated: 2026-12-12
---

## Goal

Workers may run commands through rtk with exactly the boundary they have without it: the
guard maps `rtk <cmd …>` to the argv it runs and judges that, and the rtk rewrite never
happens behind the guard's back.

PRD: [[../../prd/PRD-rtk|PRD rtk]] · Plan: [[../../plans/PLAN-rtk-guard-adr|PLAN]] ·
ADR draft: [[../decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment
(proposed) — rtk-wrapped commands"

## Gate

The amendment is **proposed**. No code and no trial before the maintainer accepts it
(Q4b, 2026-12-12). First task: read the pinned rtk release (README, hook, subcommands)
and correct the draft; the planner could not read it (`gh api` denied).

## Acceptance

- [ ] ADR-019 amendment accepted (status line changed by the maintainer)
- [ ] Closed rtk table in `cda-hook` (`push_guard.rs`, shared with `codex_guard.rs`):
      known subcommand → wrapped argv; unknown subcommand or flag → refused (test each)
- [ ] Every `guard_cases.jsonl` case that has an rtk form gives the same verdict with the
      `rtk` prefix (table test)
- [ ] `rtk git push …` handled as the amendment decides (refused, or the exact whitelist
      form only), one test per push spelling of the 2026-11-24 amendment
- [ ] `rtk init`, `rtk` config writes and any rtk command that edits agent config are
      refused for workers
- [ ] Hook order: on a worker, no command runs in a form the guard did not judge (test of
      the rendered settings: one `PreToolUse` authority)
- [ ] Template rule `Bash(rtk *)` rendered only when the guard refuses `rtk git push origin
      main` (same probe as `Bash(rm *)`, amendment 2026-12-11 (b))
- [ ] `bash scripts/verify.sh` green
