---
title: "fix(cda-dev): grok workers die on the 600 s background-wait timeout during long verify"
status: in-progress
priority: P1
updated: 2026-12-14
github_issue: 628
---

## Goal

Grok workers wait long enough for a background verify instead of exiting at grok's 600 s default.

## Acceptance

- [ ] `--dry-run` shows the grok argv with `--background-wait-timeout`
- [ ] `ORCH_GROK_BG_WAIT` overrides it (default 3600); a non-numeric value falls back to 3600
- [ ] Test asserts the flag for grok and its absence for other CLIs

## Out of scope

- Classifying a timeout exit so the orchestrator continues to verify or open a PR
