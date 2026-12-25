---
title: "refactor(kit): split cda-orchestrator into an 8 KB body plus references, with a verify size check"
status: backlog
priority: P2
updated: 2026-12-20
github_issue: 769
blocked_by: [761, 763, 788]
---

## Goal

`cda-orchestrator` body at most 8 KB, the rest in `references/` read on demand. Slice 7 of epic #682.

Plan: [[../archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 7]] · brief: first comment of the issue

## Acceptance

- [ ] `SKILL.md` at most 8 KB; every reference linked from the body.
- [ ] Before/after section table shows no dropped rule; command blocks run with `--dry-run`.
- [ ] The size check fails a 9 KB body and passes the new one; `bash scripts/verify.sh` green.
