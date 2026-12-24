---
title: "feat(cdamux): native client sandbox flags stacked in the boundary (rendering, deny patterns, Write allowances)"
status: done
priority: P1
updated: 2026-12-19
github_issue: 687
blocked_by: [685]
---

## Goal

Render each client's native sandbox flag inside the cdamux sandbox, add the deny patterns and the report / commit-message `Write` allowances. macOS-testable part of slice 3 of epic #674; the live per-client checks are [[741-boundary-native-flags-live-checks|741]]. Merge after #686 (both edit `worker.rs` and `client-parity.md`).

Plan: [[../archive/plans/PLAN-687-boundary-native-client-flags|PLAN-687]] · epic [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 3]]

## Acceptance

- [ ] `cdamux/docs/client-parity.md` lists per client the native flag and its rendered form, results marked "live check pending (#741)".
- [ ] Each rendered flag has a unit test; about 15 deny patterns are tested (denied rendered, read-only command not matched).
- [ ] A worker writes its report and commit-message file with no `Write` denial; `bash scripts/verify.sh` green.
