---
title: "test(cdamux): stop flaky home_propagation_cap_and_permanent_kill"
status: ready
priority: P1
updated: 2026-12-13
---

## Goal

Make the `cdamux-core` test `lifecycle_tmux`
`home_propagation_cap_and_permanent_kill` pass reliably in `scripts/verify.sh`.

## Evidence

- Red on PR #595 (Markdown-only diff) and PR #606 (no cdamux file touched),
  2026-12-12 and 2026-12-13.
- Symptom: the test tmux pane shows the real Claude Code welcome/onboarding
  screen, so the expected pane content never appears.
- Not yet checked on `main`.

## Hypothesis (unverified)

The test launches a real `claude` binary with a `HOME` / `CLAUDE_CONFIG_DIR`
that is not fully isolated or not pre-seeded as onboarded, so Claude shows
first-run onboarding.

From reading the test (not reproduced): it already puts a stub `claude` first
on `PATH` and points `CLAUDE_CONFIG_DIR` at a temp dir, but sets neither `HOME`
nor `XDG_CONFIG_HOME`. A real screen therefore suggests the pane does not
resolve `claude` to the stub; check that first.

`AGENTS.md`: `ORCH_TMUX` tests use a throwaway tmux server and never touch the
live config.

## Acceptance

- [ ] Failure reproduced on `main`, or the test proven to pass 5 times in a row
      on `main`.
- [ ] The test uses a stub agent binary or a pre-seeded temp config, so no real
      onboarding screen can appear.
- [ ] `HOME`, `CLAUDE_CONFIG_DIR` and `XDG_CONFIG_HOME` are temp dirs.
- [ ] That test is green in `scripts/verify.sh` 5 runs in a row.

Lane: fast if the fix is test-only.
