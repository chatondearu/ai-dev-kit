---
title: "feat(cdamux): job queue and drain — cdamux run --queue, run drain, locks projection"
status: done
priority: P2
updated: 2026-12-20
github_issue: 730
blocked_by: [729, 719, 724]
---

## Goal

A held lock queues the job; the drain is a command, not a daemon; requesters keep their lines. Slice 2 of epic #680.

Plan: [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 2]] · brief: the issue body

## Acceptance

- [ ] `cdamux run` against a held run lock (bash or Rust holder) exits 75 with the holder's run id and the ADR-020 `lock held by run <id>` notice.
- [ ] Translated `test_lock_queue.sh` and `test_lock_retry.sh` cases pass.
- [ ] Bash-queued job drained by a Rust holder and the reverse; `proj locks` rebuilds from an empty cache.
- [ ] `bash scripts/verify.sh` green; `lib/queue.sh` and `orch-lock-retry.sh` not modified.
