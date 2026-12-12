---
title: "feat(aitools): package rtk 1.3.0 and opt-in cda.aitools.rtk"
status: in-review
priority: P1
updated: 2026-12-12
---

## Goal

rtk is installed opt-in through Nix (`cda.aitools.rtk`, ADR-003). Binary only.

PRD: [[../../prd/PRD-rtk|PRD rtk]] · Plan: [[../../plans/PLAN-rtk-package|PLAN]]

Decoupled from `rtk-guard-adr` (maintainer, 2026-12-12): packaging adds no hook, `rtk init`,
`Bash(rtk *)` rule or rewrite; those stay in `rtk-guard-adr`, which now waits for this card.
Rendered configs, per-agent wiring and the fluffmind baseline moved there too.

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

- [x] `nix build .#rtk` builds a pinned rtk full edition from the rtk-ai tag (`rtk gain`
      runs); `cda.aitools.rtk.enable` (default `false`) puts it on PATH on NixOS and
      nix-darwin (eval test; darwin not built); `install.sh` never installs it (ADR-001)
- [x] The module sets `RTK_TELEMETRY_DISABLED=1` when enabled (test)
- [ ] `bash scripts/verify.sh` green
