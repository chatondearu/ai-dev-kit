---
title: "chore(kit): archive the unreferenced skills (reference graph in the PR, about 20 of 52)"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 763
blocked_by: [761]
---

## Goal

Archive the skills nothing references, with the evidence table in the PR. Slice 1 of epic #682.

Plan: [[../plans/PLAN-682-orch-removal-docs-sweep|PLAN-682 § Slice 1]] · brief: first comment of the issue

## Acceptance

- [ ] The PR body lists every skill with inbound references and the keep/archive decision; no archived skill has an inbound reference.
- [ ] `install.sh` into a temp `HOME` links exactly the kept skills; `skills/README.md` lists the same set.
- [ ] `bash scripts/verify.sh` green.
