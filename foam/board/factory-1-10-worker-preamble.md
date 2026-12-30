---
title: "feat(cdamux): a preamble true for this worker's client and boundary"
status: ready
priority: P1
updated: 2026-12-31
---

## Goal

A worker reads only what applies to it: one publishing route, and what it can run.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.10 · tier `medium`

## Acceptance

- [ ] One golden text per client and boundary pair; none holds the route of another, and an
      unknown client gets a tested generic text
- [ ] It states whether dependencies, network, a local server and a browser are available
- [ ] No command it quotes is refused by that worker's boundary, checked by a test
- [ ] It asks to keep the client's own worktree feature off
- [ ] Each text is shorter than today's
- [ ] `bash scripts/verify.sh` green
