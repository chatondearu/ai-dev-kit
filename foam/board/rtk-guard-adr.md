---
title: "feat(cda-hook): judge rtk-wrapped commands like the wrapped command (ADR-019 amendment)"
status: in-progress
priority: P1
updated: 2026-12-13
blocked_by: [rtk-package]
---

## Goal

Workers may run commands through rtk with exactly the boundary they have without it: the
guard maps `rtk <cmd …>` to the argv it runs and judges that, and the rtk rewrite never
happens behind the guard's back.

PRD: [[../../prd/PRD-rtk|PRD rtk]] · Plan: [[../../plans/PLAN-rtk-guard-adr|PLAN]] ·
ADR: [[../decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment
2026-12-12 — rtk-wrapped commands"

## Gate

**Satisfied: the amendment was accepted by the maintainer on 2026-12-12** (Q4b: no code
and no trial before that). It holds: `cda-hook` is the only rewriter (workers and
interactive Claude, no `rtk init`), `rtk git push` always refused, rtk writes under
`$CDAMUX_HOME/rtk/`; "rtk a": full edition with a per-role pipeline allowlist (no
community pipelines; "write less" everywhere; "compress reads" off for workers; "cheaper
model" and `rtk-proxy` off), `pro_hint = false`; rtk pinned to **v1.3.0**, telemetry off.
The subcommand and flag table is in the ADR (from upstream docs). First task: check it on
the v1.3.0 binary and settle the ADR's "To verify on v1.3.0" list (pipeline names and
listing, config env or flag, full edition from source, project filter files).

## Progress

First PR: the Claude worker guard and rewrite, as recorded in ADR-019 § "As built". Its
unchecked items below that name a rendered config, interactive sessions, `Bash(rtk *)` or
the module are replaced by that section or still open.

## Acceptance

- [x] ADR-019 amendment accepted (maintainer, 2026-12-12)
- [x] ADR "To verify on v1.3.0" list settled before guard code relies on it
- [ ] Telemetry off: `rtk telemetry` refused; rewritten commands and worker environments
      set `RTK_TELEMETRY_DISABLED=1` (test)
- [ ] Closed rtk table in `cda-hook` (`push_guard.rs`, shared with `codex_guard.rs`):
      known subcommand → wrapped argv; unknown subcommand or flag → refused (test each)
- [ ] Every `guard_cases.jsonl` case that has an rtk form gives the same verdict with the
      `rtk` prefix (table test)
- [ ] Any rtk line that mentions a push (`rtk git push …`, `rtk bypass git push …`) is
      refused, one test per push spelling of the 2026-11-24 amendment
- [ ] `rtk bypass <cmd>` and `rtk proxy <cmd>` judged as `<cmd>` (test)
- [ ] `--shell`, `rtk run`, `rtk gain --reset`, `rtk recall` refused (test each)
- [ ] Workers: `cat`, `head`, `tail`, `git show` never rewritten to rtk (test each)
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

## Acceptance — wiring (moved from rtk-package, maintainer 2026-12-12)

- [ ] The module renders the interactive / orchestrator rtk config: "write less" +
      "compress reads" only, `pro_hint = false` (eval test)
- [ ] cdamux worker spawn / restore and orch.sh render a per-worker config under
      `$CDAMUX_HOME/rtk/<session>/` (0600): "write less" only, `pro_hint = false` (test)
- [ ] No rendered config ever names a community pipeline, "cheaper model" or
      `rtk-proxy` (test)
- [ ] Per-agent table (claude, cursor, opencode, codex, antigravity, grok) in
      `aitools/README.md` and `cdamux/docs/client-parity.md`: wired / not wired /
      unsupported, with the reason
- [ ] Workers: rtk reached only through the accepted ADR-019 amendment (no extra hook in
      worker settings)
- [ ] Every rendered config sets `[telemetry] enabled = false`, and worker environments
      set `RTK_TELEMETRY_DISABLED=1` (test)
- [ ] Every rendered config sets `[retriever] mode = "disabled"` (no raw output stored)
      (test)
- [ ] rtk tracking database (`RTK_DB_PATH`) lands under `$CDAMUX_HOME/rtk/` (workers and
      interactive); sandboxed workers (Codex, Grok): rtk binary outside every
      sandbox-writable dir (test)

## Later (after the wiring)

- [ ] Baseline: same task set on the same fluffmind commit, rtk off then on; method and
      numbers in `foam/research/rtk-baseline-<date>.md`
