---
title: "refactor(kit): orch.sh, orch-lock-retry.sh, merge-lock.sh and orch-auto.sh become flag-mapping shims over cdamux"
status: done
priority: P2
updated: 2026-12-22
github_issue: 760
blocked_by: [755, 756, 757, 758, 759, 726, 730, 905, 906, 907, 918]
---

## Goal

Phase C: the four entry scripts become shims (flag table, `ORCH_*` read by cdamux, exit codes kept, fail closed without `cdamux`), kept for one release. Slice 11 of epic #681.

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 11]] · brief: first comment of the issue

## Acceptance

- [ ] Every invocation found by grep in `skills/`, `doc/`, `docs/`, `cdamux/prompts/`, `scripts/` maps to a `cdamux` argv in the flag table test.
- [ ] `orch-cleanup.sh` and `headless.sh` each have a shim (`cdamux run cleanup`, `cdamux run --mode headless`) or a documented replacement; their live callers (`cda-dev/conventions.md:209-210`, `aitools/prompts/bootstrap.md:82`) map in the flag table.
- [ ] A shared scenario gives the same exit code through the shim and through `cdamux`; without `cdamux` the shim exits 2.
- [ ] `bash scripts/verify.sh` green; each shim under 40 lines.
