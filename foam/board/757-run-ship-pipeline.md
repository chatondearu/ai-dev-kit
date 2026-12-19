---
title: "feat(cdamux): ship pipeline in cdamux run — verifier, review, CI watch, meta merge, verdict check in cdamux merge"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 757
blocked_by: [750, 751, 754, 730, 731]
---

## Goal

`cdamux run --repo R --issue N` goes on from the opened PR through verifier, review, CI and, for a meta PR, `cdamux merge`; `cdamux merge` refuses a PR without an approved verdict (Rust side of #668). Slice 8 of epic #681 (risk H).

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 8]] · brief: first comment of the issue

## Acceptance

- [ ] Docs-only meta issue ends merged by `cdamux merge`; a code issue ends `in-review` with an approved verdict event and no merge.
- [ ] `cdamux merge` refuses a missing or `changes_requested` verdict (exit 1) and merges an approved PR.
- [ ] A held run lock exits 75 and queues the job; `bash scripts/verify.sh` green.
