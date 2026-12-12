---
title: "feat(aitools): opt-in cda.aitools.rtk, per-agent wiring, token baseline on fluffmind"
status: in-progress
priority: P1
updated: 2026-12-12
---

## Goal

rtk is installed opt-in through Nix (`cda.aitools.rtk`, ADR-003), wired into each agent
that supports it, and its token savings are measured on fluffmind before and after.

PRD: [[../../prd/PRD-rtk|PRD rtk]] · Plan: [[../../plans/PLAN-rtk-package|PLAN]]

Decoupled from `rtk-guard-adr` (maintainer, 2026-12-12): packaging adds no hook, `rtk init`,
`Bash(rtk *)` rule or rewrite; those stay in `rtk-guard-adr`, which now waits for this card.

## Decisions (maintainer, PR #592, 2026-12-12)

- Pinned `buildRustPackage` from the rtk-ai release tag **v1.3.0** (2026-11-30, latest
  stable; `dev-1.4.0-rc.*` not used), or nixpkgs if it ships the right package (a crate
  named `rtk` on crates.io is another project). To check: the source build is the full
  edition (release assets: `rtk-<target>.tar.gz` full, `rtk-oss-<target>.tar.gz`).
- Telemetry stays disabled: no `rtk init`, `[telemetry] enabled = false`,
  `RTK_TELEMETRY_DISABLED=1`, no `RTK_TELEMETRY_URL` at build time.
- rtk writes under `$CDAMUX_HOME/rtk/`. Baseline in `foam/research/rtk-baseline-<date>.md`.
- "rtk a": full edition (Apache-2.0 + BUSL-1.1) with a pipeline allowlist per role:
  community pipelines forbidden; built-in "write less" on everywhere; built-in "compress
  reads" on in interactive sessions and orchestrators, off in workers; "cheaper model"
  and `rtk-proxy` off (revisit after the baseline); `pro_hint = false`.

## Acceptance

- [ ] `nix build .#rtk` builds a pinned rtk full edition from the rtk-ai tag (`rtk gain`
      runs); `cda.aitools.rtk.enable` (default `false`) puts it on PATH on NixOS and
      nix-darwin; `install.sh` never installs it (ADR-001)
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
- [ ] Every rendered config sets `[telemetry] enabled = false`, and the module and worker
      environments set `RTK_TELEMETRY_DISABLED=1` (test)
- [ ] Every rendered config sets `[retriever] mode = "disabled"` (no raw output stored)
      (test)
- [ ] rtk tracking database (`RTK_DB_PATH`) lands under `$CDAMUX_HOME/rtk/` (workers and
      interactive);
      sandboxed workers (Codex, Grok): rtk binary outside every sandbox-writable dir (test)
- [ ] Baseline: same task set on the same fluffmind commit, rtk off then on; method and
      numbers in `foam/research/rtk-baseline-<date>.md`
- [ ] `bash scripts/verify.sh` green
