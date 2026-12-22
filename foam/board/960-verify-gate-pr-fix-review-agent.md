---
title: "fix(cdamux): verify-gate in issue runs, pr-fix review and CI watch before exit 0, pr-fix agent fallback"
status: backlog
priority: P2
updated: 2026-12-22
github_issue: 960
blocked_by: [959]
---

## Goal

Audit findings I1, I2, I3 (part of #681).

Plan: [[../plans/PLAN-681-orch-parity-shim|PLAN-681]] · brief: issue body

## Acceptance

- [ ] I1: `verify-gate` runs once after review in an issue run; a behind meta PR re-verifies at `gate`.
- [ ] I2: pr-fix exits 0 only after review, CI green and mergeable.
- [ ] I3: pr-fix resolves an agent with `ORCH_AGENT` unset, and a `--queue` job never fails later for lack of one.
- [ ] One test per item; `bash scripts/verify.sh` green.
