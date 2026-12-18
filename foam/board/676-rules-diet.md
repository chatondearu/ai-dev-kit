---
title: "chore(kit): rules diet — shrink always-injected rules"
status: in-progress
priority: P1
updated: 2026-12-18
github_issue: 676
---

## Goal

Cut the ~39 KB injected before the first prompt; ADHD shape and KISS stay always-on, compressed.

PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · fast lane (this card is the contract)

## Acceptance

- [ ] Assembled CLAUDE.md <= 3072 bytes and AGENTS.md <= 2048 bytes (checked in verify or the assemble script).
- [ ] SessionStart hook output <= 1 KB; nix-develop rule text in at most 2 files.
- [ ] `bash scripts/verify.sh` green.
