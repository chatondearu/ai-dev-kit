---
title: "fix(cdamux): sandboxed workers cannot use the project toolchain (nix, mise, node, java)"
status: in-progress
priority: P1
updated: 2026-12-23
github_issue: 1036
blocked_by: []
---

## Goal

A worker under `--guard=sandbox` can run its project's verify command on a Nix or mise project. Decision: [[../decisions/ADR-028-effect-based-worker-boundary]] amendment 2026-12-23.

## Acceptance

- [x] Private, capped, disposable Nix cache for Nix projects; `default_nix_cache` host opt-in.
- [x] The worker prompt names `cdamux worker fetch` for network git.
- [x] Opted-in projects get the dev shell `PATH` / `*_HOME`; mise config trusted inside the sandbox.
- [ ] Live (maintainer): a sandboxed worker runs the verify command of a Nix project and of a mise project.
- [ ] `bash scripts/verify.sh` result stated.
