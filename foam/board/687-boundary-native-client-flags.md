---
title: "feat(cdamux): native client sandbox flags stacked in the boundary, after live checks"
status: ready
priority: P1
updated: 2026-12-19
github_issue: 687
blocked_by: [685]
---

## Goal

Stack each client's native sandbox inside the cdamux sandbox, only for flags verified live. Slice 3 of epic #674.

Plan: [[../plans/PLAN-687-boundary-native-client-flags|PLAN-687]] · epic [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 3]]

## Acceptance

- [ ] `cdamux/docs/client-parity.md` lists per client the native flag, live-check date and result.
- [ ] Each kept flag has a spawn test; each rejected flag has a one-line reason.
- [ ] A worker writes its report and commit-message file with no `Write` denial; `bash scripts/verify.sh` green.
