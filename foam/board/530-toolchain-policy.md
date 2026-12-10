---
title: "docs(adr-013): toolchain policy — mise.toml → mise, else nix, ask on missing tool"
status: in-progress
priority: P1
updated: 2026-12-10
github_issue: 530
---

## Goal

Rule, skill `nix-develop-shell` and worker preamble carry the ADR-013 amendment 2026-12-10 (rules 1–4); the amendment itself shipped with PRD-530.

Fast lane: the issue body is the brief. PRD: [[../../prd/PRD-530-toolchain-policy-and-worktree-trust|PRD-530]]

## Acceptance

- [ ] `rules/nix-develop-shell.md` (+ re-assembled CLAUDE.md), skill and `cdamux/prompts/worker-preamble.md` say the same ladder and the missing-tool `ask`
- [ ] `bash scripts/verify.sh` passes
