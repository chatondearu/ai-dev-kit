---
title: "chore(kit): delete the bash orchestration harness (orch.sh, lib, merge-lock, queue scripts) and its tests"
status: done
priority: P2
updated: 2026-12-24
github_issue: 767
---

Unblocked 2026-12-23: cdamux 0.1.0 shipped with the shims (maintainer confirmed on #767).

## Goal

Phase D: delete the scripts and tests once one release has shipped with the shims (maintainer confirms on the issue). Slice 5 of epic #682.

Plan: [[../archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 5]] · brief: first comment of the issue

## Acceptance

- [x] The listed scripts and `tests/` are gone; the grep for the six names (`orch.sh`, `orch-lock-retry`, `merge-lock.sh`, `orch-auto`, `orch-cleanup`, `headless.sh`) is empty outside `doc/`, `docs/`, foam history and ADRs.
- [x] `cdamux run --dry-run` and `cdamux merge` still find prompts and `tiers.tsv`.
- [x] `install.sh` into a temp `HOME` and `scripts/doctor.sh` pass; `bash scripts/verify.sh` green.
