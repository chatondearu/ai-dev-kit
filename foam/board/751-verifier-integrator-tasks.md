---
title: "feat(cdamux): grounding verifier and integrator as task kinds, verifier failure feeds the quality class"
status: done
priority: P2
updated: 2026-12-20
github_issue: 751
blocked_by: [724, 725, 677]
---

## Goal

`kind=verify` and `kind=integrate` tasks; a verifier failure is the `quality` class of #725. Slice 2 of epic #681 (rows 14, 15, risk L).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 2]] · brief: first comment of the issue

## Acceptance

- [ ] A stub verifier failing on an added `TODO` quotes the hunk, retries once at the same tier, then stops rc 4.
- [ ] A missing `verifier.md` or `integrator.md` blocks; waivers behave as in bash.
- [ ] Two issue tasks and an integrator end in one throwaway worktree with `aggregates` edges; `bash scripts/verify.sh` green.
