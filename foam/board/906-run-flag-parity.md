---
title: "feat(cdamux): cdamux run flag parity — repeated --issue, --sandbox, --graph-plan"
status: done
priority: P2
updated: 2026-12-22
github_issue: 906
---

## Goal

`cdamux run` accepts what the `orch.sh` shim of #760 has to map.

Plan: [[../archive/plans/PLAN-906-run-flag-parity|PLAN-906]]

## Acceptance

- [ ] Repeated `--issue` with `orch.sh` semantics; `--graph-plan` runs the fan-out.
- [ ] `--sandbox`, `--force-clean` implemented or the difference recorded in ADR-033.
- [ ] `bash scripts/verify.sh` green.
