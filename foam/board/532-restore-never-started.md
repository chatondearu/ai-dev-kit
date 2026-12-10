---
title: "fix(cdamux): restore must not --resume a conversation that never started"
status: in-progress
priority: P1
updated: 2026-12-10
github_issue: 532
---

## Goal

`restore` / `restart` resume only a conversation that started; a pre-assigned id that never started gets a fresh launch with the stored prompt, flags and account.

Fast lane: the issue body is the brief. PRD: [[../../prd/PRD-530-toolchain-policy-and-worktree-trust|PRD-530]]

## Acceptance

- [ ] Never-started id → fresh launch; started id → `--resume` as today; old registry rows load
- [ ] `cargo test --workspace` (cdamux) and `bash scripts/verify.sh` pass
