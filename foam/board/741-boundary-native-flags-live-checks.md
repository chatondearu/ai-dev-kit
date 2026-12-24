---
title: "feat(cdamux): live per-client checks of native sandbox flags (owner-run)"
status: backlog
priority: P1
updated: 2026-12-19
github_issue: 741
blocked_by: [687]
---

## Goal

Run each native sandbox flag nested under `worker sandbox-run` with the real client, fill the parity table, unwire flags that fail. Needs installed, logged-in clients, so owner-run like #686. Slice 3b of epic #674, split out of #687.

Plan: [[../archive/plans/PLAN-687-boundary-native-client-flags|PLAN-687]] · epic [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 3]]

Owner decision 2026-12-19: runs in the final QA at plan end ([[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Final QA at plan end]]); it does not gate #688.

## Acceptance

- [ ] Every row of the `client-parity.md` table has a date and a verdict (or "not checked" with the reason).
- [ ] Each rejected flag is unwired with a one-line reason; each kept flag still passes its spawn test.
- [ ] `bash scripts/verify.sh` green.
