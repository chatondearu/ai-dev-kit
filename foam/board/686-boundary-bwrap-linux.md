---
title: "feat(cdamux): Linux bubblewrap renderer and spawn detection for the boundary plan"
status: done
priority: P1
updated: 2026-12-20
github_issue: 686
blocked_by: [685]
---

## Goal

Render the `BoundaryPlan` with bubblewrap and detect user-namespace support at spawn. Needs a Linux host for live acceptance. Slice 2 of epic #674.

Plan: [[../archive/plans/PLAN-686-boundary-bwrap-linux|PLAN-686]] · epic [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 2]]

Owner decision (2026-12-19): implement and unit-test on macOS (argv goldens, no live bwrap); the PR body ends with the one command to run on neo-nix; the live check moved to the final QA at plan end (owner decision 2026-12-19, PLAN-674) and no longer gates the merge.

## Acceptance

- [ ] bwrap argv per client matches a golden test.
- [ ] On Linux, a write outside the worktree and a network call outside the broker fail for each client, and an allowlisted domain through the proxy works (forwarder shim, see the plan decision). Merges before #687.
- [ ] Without user namespaces, spawn exits with an `ask` naming the fix; `bash scripts/verify.sh` green.
