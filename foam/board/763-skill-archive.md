---
title: "chore(kit): archive the unreferenced skills (reference graph in the PR, about 20 of 52)"
status: done
priority: P2
updated: 2026-12-22
github_issue: 763
---

## Goal

Archive the skills nothing references, with the evidence table in the PR. Slice 1 of epic #682.

Plan: [[../archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 1]] · brief: first comment of the issue

## Acceptance

- [x] The PR body lists the archived skills with their inbound references and the skills kept despite few or none; no archived skill is referenced by a kept one.
- [x] `install.sh` into a temp `HOME` links exactly the kept skills; `skills/README.md` lists the same set.
- [x] `bash scripts/verify.sh` green.
