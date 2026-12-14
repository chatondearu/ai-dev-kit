---
title: "test(cdamux): tmux tests not hermetic and leak servers"
status: in-review
priority: P1
updated: 2026-12-14
github_issue: 641
---

## Goal

Throwaway tmux panes must not start the operator's `claude`, and each test server must die on every exit path.

## Acceptance

- [x] Panes use `SHELL=/bin/sh` and a temp `HOME` / `XDG_CONFIG_HOME`; a test fails if a pane resolves `claude` outside the stub dir
- [x] Each `tmux -L cdamux-*-test` server is killed on Drop, including panics, with a per-run socket name
- [x] `bash scripts/verify.sh` is green under the host login shell, and no new `tmux -L cdamux-*-test` server is left

## Out of scope

- Changing production pane shell selection
- Killing tmux servers that are not started by these tests
