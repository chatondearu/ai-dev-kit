---
title: "test(cdamux): cdamux tmux integration tests fail on main (5 files)"
status: ready
priority: P1
updated: 2026-12-23
---

**Triage 2026-12-23 — likely done, host run missing.** `961baa34` (temp `HOME` /
`XDG_CONFIG_HOME`, `/bin/sh` test server) postdates the evidence below. The five files ran
5 times in a row inside a worker (text guard): 10 tests passed each time. Left: the same
5 runs on the host, then `done`.

## Goal

Make the `cdamux` tmux integration tests pass reliably on the host and inside a cdamux
worker: `lifecycle_tmux`, `orch_loop_tmux`, `orch_tmux`, `worker_account_tmux`,
`worker_tmux`.

## Evidence

- Red on PR #595 (Markdown-only diff) and PR #606 (no cdamux file touched),
  2026-12-12 and 2026-12-13: `lifecycle_tmux`
  `home_propagation_cap_and_permanent_kill`.
- Symptom there: the test tmux pane shows the real Claude Code welcome/onboarding
  screen, so the expected pane content never appears.
- PR #610 review, on `origin/main` @1a6861e: `cargo test --no-fail-fast` in `cdamux/`,
  run inside a cdamux worker, fails exactly the five test files above. So this is not
  only one flaky test.
- Not yet checked on the host.

## Hypotheses (unverified)

1. `home_propagation`: the test launches a real `claude` binary with a `HOME` /
   `CLAUDE_CONFIG_DIR` that is not fully isolated or not pre-seeded as onboarded, so
   Claude shows first-run onboarding. From reading the test (not reproduced): it already
   puts a stub `claude` first on `PATH` and points `CLAUDE_CONFIG_DIR` at a temp dir, but
   sets neither `HOME` nor `XDG_CONFIG_HOME`. A real screen therefore suggests the pane
   does not resolve `claude` to the stub; check that first.
2. The tmux tests break when run inside a cdamux worker / sandbox (environment, `TMUX`
   variables, the real `claude` binary).

`AGENTS.md`: `ORCH_TMUX` tests use a throwaway tmux server and never touch the
live config.

## Acceptance

- [ ] All five test files are green 5 runs in a row, both on the host and inside a worker,
      or a test is marked `#[ignore]` with a reason when the environment cannot support it.
- [ ] No test can show a real onboarding screen: stub agent binary or pre-seeded temp
      config.
- [ ] `HOME`, `CLAUDE_CONFIG_DIR` and `XDG_CONFIG_HOME` are temp dirs.

Lane: fast if the fix is test-only.
