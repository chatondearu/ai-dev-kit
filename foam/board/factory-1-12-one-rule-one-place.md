---
title: "docs(skills): remove contradictory rules and check them in verify"
status: ready
priority: P1
updated: 2026-12-31
---

## Goal

No kit text tells a worker to do what another text or its boundary refuses.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.12 · tier `medium`

## Acceptance

- [ ] One rule each for: a missing review verdict (`error`, not `changes_requested`); catching
      up with the default branch (rebase, never a merge, in both worker settings templates);
      multi-line commit text (a file, not a heredoc)
- [ ] No skill hard-codes `~/.cursor/skills`; no generic prompt hard-codes `cargo test`
- [ ] The retro skill asks nothing a sandboxed worker cannot do
- [ ] `verify.sh` fails when one of these comes back, tested on a planted case
- [ ] `bash scripts/verify.sh` green
