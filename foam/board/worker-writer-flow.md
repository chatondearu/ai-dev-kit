---
title: "fix(cdamux): a default worker runs the writer flow unattended"
status: in-progress
priority: P0
updated: 2026-12-10
---

## Goal

A default Claude worker branches, commits, pushes its own branch and opens a PR with no
denial, without weakening the ADR-019 boundary: allowlist, push guard, per-project
opt-in, `--unguarded`, ADR-019 amendment, worker prompts.

Plan: [[../../plans/PLAN-worker-writer-flow-permissions|PLAN]] · PRD: [[../../prd/PRD-worker-writer-flow-unattended|PRD]]

Related: #534 ports the guards to Rust and must keep the new rules.

## Acceptance

- [ ] In a scratch repo with a local bare remote, a fresh `cdamux worker spawn` worker
      branches, commits and pushes with no denial; `gh pr create` is shown allowed by
      the guard / settings test
- [ ] Guard tests cover allowed and refused pushes, with `push.autoSetupRemote=true`
