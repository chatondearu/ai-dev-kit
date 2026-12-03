---
title: "fix(orch): replace a mode-0444 worker push guard on re-spawn"
status: in-progress
priority: P0
updated: 2026-12-03
github_issue: 460
---

## Goal

Replace `.orch/run/worker-push-guard.mjs` even when it is mode `0444`, and do not leave the installed guard mode `0444`.

## Acceptance

- [ ] Second install succeeds against a `0444` destination
- [ ] Installed mode is owner-writable and bytes match the template
- [ ] Plan: `plans/PLAN-460-guard-mode-0444.md`
