---
title: "feat(cdamux): cdamux verify — level resolution, untrusted allowlist and failure class on verify events"
status: done
priority: P2
updated: 2026-12-19
github_issue: 720
blocked_by: [673]
---

## Goal

`cdamux verify --level slice|pr|gate` with the 5-step resolution of `lib/verify.sh`, failure class and `verify.*` events. Slice 1 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 1]] · brief: the issue body

## Acceptance

- [ ] Translated verify tests pass; resolution order asserted step by step, fail-closed included.
- [ ] `verify.start` / `verify.end` (level, rc, class) in the log; untrusted allowlist enforced.
- [ ] `bash scripts/verify.sh` green; `lib/verify.sh` not modified.
