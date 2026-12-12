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

## Acceptance

- [ ] `nix build .#rtk` builds a pinned rtk; `cda.aitools.rtk.enable` (default `false`)
      puts it on PATH on NixOS and nix-darwin; `install.sh` never installs it (ADR-001)
- [ ] Per-agent table (claude, cursor, opencode, codex, antigravity, grok) in
      `aitools/README.md` and `cdamux/docs/client-parity.md`: wired / not wired /
      unsupported, with the reason
- [ ] Workers: rtk reached only through the accepted ADR-019 amendment (no extra hook in
      worker settings)
- [ ] Sandboxed workers (Codex, Grok): rtk binary outside every sandbox-writable dir; its
      own writes handled as the PRD decides (test or documented residual)
- [ ] Baseline: same task set on the same fluffmind commit, rtk off then on; method and
      numbers recorded where the PRD says
- [ ] `bash scripts/verify.sh` green
