---
title: "feat(orch): queue jobs for the run that holds the repo lock"
status: in-progress
priority: P1
updated: 2026-12-11
github_issue: 549
---

## Goal

On exit 75, hand the job to the run holding `.orch/orch.lock` via a durable queue instead of waiting; the holder drains it into its pool and the requester gets the job's lines.

## Acceptance

- [ ] Lock held → one job file, `queued for run <id>`, exit 0
- [ ] Holder drains between slots; terminal lines reach the requester (1a)
- [ ] Dedupe: one worker per issue / PR
- [ ] Durable: leftovers drained by the next run; lock freed mid-enqueue → drain run; dead run's claims requeued (2a)
- [ ] Enqueue failure → #462 wait + one retry
- [ ] Plan: `plans/PLAN-549-orch-lock-queue.md`
