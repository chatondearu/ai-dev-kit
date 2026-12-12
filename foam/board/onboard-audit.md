---
title: "feat(skills): cda-onboard audit — report project gaps, propose worker opt-in"
status: in-progress
priority: P1
updated: 2026-12-12
---

## Goal

A portable skill `cda-onboard audit` reports what a project lacks for the kit (agents /
foam, toolchain, cdamux roots and worker opt-in, modules) with the exact fix for each, and
records the result in `.cda/onboard.json`.

PRD: [[../../prd/PRD-cda-onboard|PRD cda-onboard]] · Plan: [[../../plans/PLAN-onboard-audit|PLAN]]

## Decisions (maintainer, 2026-12-12)

- One skill, modes `audit` and `enable <module>` (Q1a); Markdown + bash; per-client table.
- cdamux config (Q2a): writes `[[projects.roots]]` and `[worker.projects."<path>"] allow`
  after showing the diff when the config is not Nix-managed; prints the content + a host
  prompt when it is; never writes permissions when `CDAMUX_AGENT_ID` is set (ADR-019).
- State file `.cda/onboard.json` (Q3a). Trial project: fluffmind (Q6a).
- `orch.sh` workers do not honour `[worker.projects]` yet:
  [[worker-readonly-allowlist]].
- PR #592 review: Nix host → patch + prompt (no new `cda.aitools` option); validation by a
  new `cdamux config check` (no bash copy); `.cda/onboard.json` committed; `kit_rev` = Nix
  store path, "differs" is enough; skill in `skills/core/cda-onboard/`.

## Acceptance

- [ ] On fluffmind the audit proposes at least the four `allow` entries listed in the PRD
      (`pnpm install`, `pnpm build`, `pnpm run test:parity`, `pnpm exec playwright`)
- [ ] `cdamux config check` runs `worker_optin.rs` `validate_entry` on given entries (and
      the config file); the audit uses it, so a bare runner (`pnpm`, `pnpm exec`, `npx`,
      `bash`) is never proposed (test)
- [ ] Not Nix-managed: the diff is shown, then appended; existing text and comments kept;
      a second run changes nothing (test on a temp `XDG_CONFIG_HOME`)
- [ ] Nix-managed (file resolves into `/nix/store`): nothing is written; the patch and a
      host-config prompt are printed (test)
- [ ] With `CDAMUX_AGENT_ID` set: nothing is written to the cdamux config (test)
- [ ] `.cda/onboard.json` written (and meant to be committed) with `schema`, `kit_rev`
      (Nix store path of the kit), `cdamux_version`, `modules`, `audited_at`
- [ ] Boundary table with `cda-agents`, `nix-direnv-setup` / `nix-develop-shell`,
      `scripts/doctor.sh` in the SKILL.md; per-client table, unsupported client reported
- [ ] `bash scripts/verify.sh` green
