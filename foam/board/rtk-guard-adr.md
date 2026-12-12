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
(Q4b, 2026-12-12). PR #592 decisions are in it: `cda-hook` is the only rewriter (workers and
interactive Claude, no `rtk init`), `rtk git push` always refused, rtk writes under
`$CDAMUX_HOME/rtk/`; "rtk a": full edition with a per-role pipeline allowlist (no
community pipelines; "write less" everywhere; "compress reads" off for workers; "cheaper
model" and `rtk-proxy` off), `pro_hint = false`. First task: list the pinned release's
subcommands, flags and built-in pipeline names (README facts are in the PRD; entries
marked *(to check)* in the draft are not) and correct the draft.

## Acceptance

- [ ] ADR-019 amendment accepted (status line changed by the maintainer)
- [ ] Closed rtk table in `cda-hook` (`push_guard.rs`, shared with `codex_guard.rs`):
      known subcommand → wrapped argv; unknown subcommand or flag → refused (test each)
- [ ] Every `guard_cases.jsonl` case that has an rtk form gives the same verdict with the
      `rtk` prefix (table test)
- [ ] Any rtk line that mentions a push (`rtk git push …`, `rtk bypass git push …`) is
      refused, one test per push spelling of the 2026-11-24 amendment
- [ ] `rtk bypass <cmd>` judged as `<cmd>` (test)
- [ ] `rtk init`, every pipeline-management form (`rtk pipeline add github:…`, install,
      enable…), `rtk-proxy`, `rtk` config writes and any rtk command that edits agent
      config are refused, one test each
- [ ] Rewrite gate: no rewrite when the active rtk config differs from the rendered one or
      rtk lists a pipeline outside the role's allowlist (test each); the typed command
      then runs unchanged with one warning
- [ ] Hook order: `cda-hook` rewrites to the rtk form only after allowing, never a push
      line; on a worker no command runs in a form the guard did not judge (test of the
      rendered settings: one `PreToolUse` authority, no rtk hook)
- [ ] Interactive Claude: the same `cda-hook` rewrite, wired without `rtk init`
- [ ] Template rule `Bash(rtk *)` rendered only when the guard refuses `rtk git push origin
      main` (same probe as `Bash(rm *)`, amendment 2026-12-11 (b))
- [ ] `bash scripts/verify.sh` green
