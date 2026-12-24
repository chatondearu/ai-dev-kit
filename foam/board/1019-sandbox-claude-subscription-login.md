---
title: "fix(cdamux): a sandboxed Claude worker starts unattended with a subscription token (release blocker)"
status: in-review
priority: P1
updated: 2026-12-24
github_issue: 1019
blocked_by: []
---

## Goal

`cdamux worker spawn` (default guard) starts a Claude worker with no theme, login or trust screen, using a `claude setup-token` token. Note: [[../decisions/ADR-028-effect-based-worker-boundary]] amendment 2026-12-23.

## Acceptance

- [ ] Tests; `bash scripts/verify.sh` result stated.
- [x] Live (maintainer): token file in place, a spawned Claude worker reaches its first turn with no prompt. Done on neo-nix 2026-12-23; the two checks below are not.
- [ ] Live (maintainer): same with only `keys/claude` (API key).
- [ ] Live (maintainer): `cdamux restore` of that worker shows no prompt.
