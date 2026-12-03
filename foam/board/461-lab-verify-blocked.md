---
title: "fix(orch): treat lab and daemon verify failures as blocked"
status: in-review
priority: P0
updated: 2026-12-03
github_issue: 461
---

## Goal

A verify step that is lab up/down, compose, missing containers, or a podman/docker daemon failure is `blocked` plus a parent report, not a graph-fix hop.

## Acceptance

- [x] Lab-up log blocks and does not schedule `graph fix`
- [x] A product test failure still schedules a fix hop
- [x] Plan: `plans/PLAN-461-lab-verify-blocked.md`
