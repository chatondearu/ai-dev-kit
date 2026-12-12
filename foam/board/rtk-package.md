---
title: "feat(aitools): opt-in cda.aitools.rtk, per-agent wiring, token baseline on fluffmind"
status: ready
priority: P1
updated: 2026-12-12
blocked_by: [rtk-guard-adr]
---

## Goal

rtk is installed opt-in through Nix (`cda.aitools.rtk`, ADR-003), wired into each agent
that supports it, and its token savings are measured on fluffmind before and after.

PRD: [[../../prd/PRD-rtk|PRD rtk]] · Plan: [[../../plans/PLAN-rtk-package|PLAN]]

## Decisions (maintainer, PR #592, 2026-12-12)

- Pinned `buildRustPackage` from an rtk-ai release tag (or nixpkgs if it ships the right
  package; a crate named `rtk` on crates.io is another project).
- rtk writes under `$CDAMUX_HOME/rtk/`. Baseline in `foam/research/rtk-baseline-<date>.md`.
- Proposed: OSS edition only (no pipeline engine, no proxy), `pro_hint = false`.

## Acceptance

- [ ] `nix build .#rtk` builds a pinned rtk OSS edition from the rtk-ai tag (`rtk gain`
      runs); `cda.aitools.rtk.enable` (default `false`) puts it on PATH on NixOS and
      nix-darwin with rtk `config.toml` `[display] pro_hint = false`; `install.sh` never
      installs it (ADR-001)
- [ ] No pipeline engine in the build (`rtk pipeline` absent or refused)
- [ ] Per-agent table (claude, cursor, opencode, codex, antigravity, grok) in
      `aitools/README.md` and `cdamux/docs/client-parity.md`: wired / not wired /
      unsupported, with the reason
- [ ] Workers: rtk reached only through the accepted ADR-019 amendment (no extra hook in
      worker settings)
- [ ] rtk tracking and tee files land under `$CDAMUX_HOME/rtk/` (workers and interactive);
      sandboxed workers (Codex, Grok): rtk binary outside every sandbox-writable dir (test)
- [ ] Baseline: same task set on the same fluffmind commit, rtk off then on; method and
      numbers in `foam/research/rtk-baseline-<date>.md`
- [ ] `bash scripts/verify.sh` green
