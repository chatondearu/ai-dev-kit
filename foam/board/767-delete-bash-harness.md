---
title: "chore(kit): delete the bash orchestration harness (orch.sh, lib, merge-lock, queue scripts) and its tests"
status: ready
priority: P2
updated: 2026-12-23
github_issue: 767
blocked_by: [762, cdamux-release-cadence]
---

**Triage 2026-12-23 — blocked.** #762 is closed. Still missing: a release that ships the
shims ([[cdamux-release-cadence]], no tag yet) and the maintainer's confirmation on #767.

## Goal

Phase D: delete the scripts and tests once one release has shipped with the shims (maintainer confirms on the issue). Slice 5 of epic #682.

Plan: [[../plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 5]] · brief: first comment of the issue

## Acceptance

- [ ] The listed scripts and `tests/` are gone; the grep for the six names (`orch.sh`, `orch-lock-retry`, `merge-lock.sh`, `orch-auto`, `orch-cleanup`, `headless.sh`) is empty outside `doc/`, `docs/`, foam history and ADRs.
- [ ] `cdamux run --dry-run` and `cdamux merge` still find prompts and `tiers.tsv`.
- [ ] `install.sh` into a temp `HOME` and `scripts/doctor.sh` pass; `bash scripts/verify.sh` green.
