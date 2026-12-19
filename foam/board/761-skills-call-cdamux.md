---
title: "docs(kit): skills, prompts, routing and rules call cdamux run|merge|task instead of the bash scripts"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 761
blocked_by: [760]
---

## Goal

Phase C text of audit §8: skills, prompts, `kiss.rs` routing, rules and cdamux docs name `cdamux`. Slice 12 of epic #681.

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 12]] · brief: first comment of the issue

## Acceptance

- [ ] The grep for the four script names over `skills`, `cdamux/prompts`, `cdamux/crates`, `rules`, `AGENTS.md`, `claude` matches only the shims, their tests and a "kept for one release" note.
- [ ] Every command block runs with `--dry-run` or `--help`; kiss routing tests pass; `claude/CLAUDE.md` regenerated under its cap.
- [ ] `bash scripts/verify.sh` green.
