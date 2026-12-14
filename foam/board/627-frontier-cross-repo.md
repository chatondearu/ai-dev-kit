---
title: "fix(cda-dev): frontier treats cross-repo Blocked by refs as same-repo issues"
status: in-progress
priority: P1
updated: 2026-12-14
github_issue: 627
---

## Goal

`Blocked by: owner/repo#N` is checked in that repo. An unresolvable ref is held as not found, not as an open same-repo issue.

## Acceptance

- [ ] Same-repo `#N`, cross-repo closed, cross-repo open, and unresolvable refs are covered by `skills/core/cda-dev/scripts/tests/test_frontier.sh`

## Out of scope

- Foam card `blocked_by` (list-ready already uses card status)
- GitHub issue URLs (`https://github.com/owner/repo/issues/N`)
