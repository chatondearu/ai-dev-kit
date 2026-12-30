---
title: "fix(cdamux): spawn succeeds the first time or says what to type"
status: ready
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-10-worker-preamble]
---

## Goal

No spawn fails once and then works unchanged. The time limits of network git are a separate card,
[[git-fail-fast]]; the empty prompt file is item 7 of [[orch-prfix-and-guard-gaps]].

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.11 · tier `medium`

## Acceptance

- [ ] Creating the worktree and fetching the default branch are bounded and retried once
- [ ] `--here` on a dirty tree names the paths and the command to use instead
- [ ] A spawn without a spec is refused before a worktree exists; item 7 of
      [[orch-prfix-and-guard-gaps]] passes
- [ ] The default of `--guard` can be set in the host config; unset, nothing changes
- [ ] `bash scripts/verify.sh` green
