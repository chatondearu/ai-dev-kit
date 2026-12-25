---
title: "feat(cdamux): ship pipeline in cdamux run — verifier, review, CI watch, meta merge, verdict check in cdamux merge"
status: done
priority: P2
updated: 2026-12-20
github_issue: 757
blocked_by: [750, 751, 754, 730, 731]
---


## Goal

`cdamux run --repo R --issue N` goes on from the opened PR through verifier, review, CI and, for a meta PR, `cdamux merge`; `cdamux merge` refuses a PR without an approved verdict (Rust side of #668). Slice 8 of epic #681 (risk H).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 8]] · brief: first comment of the issue

## Acceptance

- [x] Docs-only meta issue ends merged by `cdamux merge`; a code issue ends `in-review` with an approved verdict event and no merge.
- [x] `cdamux merge` verdict table: approved and skipped (both for the PR head sha) merge; `changes_requested`, missing, and a stale verdict (sha is not the head, e.g. after a push or rebase) refuse with exit 1.
- [x] One head-poll implementation: the #731 copy is replaced by the #754 helper (this card owns the dedupe; no follow-up PR).
- [x] A held run lock exits 75 and queues the job; `bash scripts/verify.sh` green.
