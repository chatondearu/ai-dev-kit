---
title: "feat(cdamux): job queue and drain — cdamux run --queue, run drain, locks projection"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 730
blocked_by: [729, 719]
---

## Goal

A held lock queues the job; the drain is a command, not a daemon; requesters keep their lines. Slice 2 of epic #680.

Plan: [[../plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 2]] · brief: the issue body

## Acceptance

- [ ] Translated `test_lock_queue.sh` and `test_lock_retry.sh` cases pass.
- [ ] Bash-queued job drained by a Rust holder and the reverse; `proj locks` rebuilds from an empty cache.
- [ ] `bash scripts/verify.sh` green; `lib/queue.sh` and `orch-lock-retry.sh` not modified.
