---
title: "refactor(skills): move the cdamux orchestrator skill under cdamux/"
status: ready
priority: P0
updated: 2027-01-02
---

## Goal

`cda-orchestrator` is the manual of the cdamux CLI: it lives with cdamux and is linked
only when cdamux is present. **This week** (week of 2027-01-02).

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 2

## Acceptance

- [ ] The skill is under `cdamux/skills/`, with the same name
- [ ] `install.sh` (and the Nix module if it lists skills) links it when cdamux is present
      and not otherwise; tested with a temporary `HOME`
- [ ] An orchestrator session still finds it
- [ ] The `cdamux run` part of `cda-graph` is moved too, or the reason it stays is written
      in the PR
- [ ] `bash scripts/verify.sh` green
