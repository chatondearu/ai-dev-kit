---
title: "fix(orch): repo lock fd leaks into long-lived cdamux msg wake and outlives the run"
status: in-progress
priority: P1
updated: 2026-12-10
github_issue: 550
---

## Goal

The repo lock `.orch/orch.lock` is held only by the `orch.sh` run that took it,
never by a child that outlives it.

## Agent Brief

Fast lane (owner GO 2026-12-11, no PRD or plan). The body of issue #550 is the
contract; this section adds the root cause and where to fix it.

### Root cause

1. `skills/core/cda-dev/scripts/lib/lock.sh:23` takes the lock with
   `exec 8>"$lock"` + `flock -n 8`. Every child inherits fd 8.
2. `_orch_release_lock` (`lock.sh:8`) does nothing in flock mode: the lock lasts
   until the last copy of fd 8 is closed.
3. `orch.sh` reports to its parent with `cdamux msg send`
   (`lib/cdamux_state.sh:223`). When the recipient is busy or not quiet yet,
   `msg_send` starts a detached `cdamux msg wake <id>` through
   `spawn_background` (`cdamux/crates/cdamux-core/src/msg.rs:701`). It nulls
   stdio but leaves fds 3 and up open.
4. The waker is long-lived by design: `run_waker` (`msg.rs:972`) retries until it
   can type the wake line, up to `WAKER_MAX` = 6 h. It keeps the lock all that
   time, and every `orch-lock-retry.sh` on the repo waits.

`cdamux msg drain --retry` (`say.rs:264`) uses the same `spawn_background`, so
one fix there covers both.

### Fix

- **Release explicitly:** `flock -u 8` in `_orch_release_lock`. It frees the lock
  even while a child still holds a copy of the fd. Only the owning shell may call
  it.
- **Rust:** in `spawn_background`, set close-on-exec on every fd from 3 up
  (`pre_exec`). Mark rather than close, so the exec error pipe of `Command` keeps
  working. Keep it building on macOS.
- **Shell:** `8>&-` on the `cdamux` calls in `lib/cdamux_state.sh` and on
  backgrounded processes (heartbeat, `cdamux_state.sh:398`; progress dashboard).
  This covers a SIGKILLed run, where no exit trap releases the lock. `lock.sh:88`
  already does this for the perl helper.
- **Diagnostic:** the `lock held` line of `orch-lock-retry.sh` names the holder
  pid and command (from `/proc/*/fd`) and says when it is not an `orch.sh`.

Do not shorten or time out the waker: it never blocks its caller, and the long
retry is intended (ADR-018).

Same pattern, not observed: `orch_merge_lock_release` (`lock.sh:107`) only closes
fd 9, so a child holding a copy would keep `.orch/merge.lock`.

### Regression test

New `scripts/tests/test_lock_fd_leak.sh` (skip when `flock` is absent):

1. Put a stub `cdamux` on `PATH` whose `msg send` starts a background `sleep`
   with stdio redirected, and records its pid.
2. Run `orch.sh` on a fixture repo with `CDAMUX_AGENT_ID` set and a stub agent
   (setup as in `test_lock.sh`).
3. After the run exits, assert the sleeper is still alive **and**
   `flock -n <repo>/.orch/orch.lock -c true` succeeds.

On the Rust side, one test: a child started like a background helper does not
keep a flock held on an inherited fd.

## Acceptance

- [ ] After the run exits, a leftover `cdamux msg wake` / background child does not hold `.orch/orch.lock` (test)
- [ ] `lock held` lines name the holder pid and command
- [ ] `bash scripts/verify.sh` and `cargo test --workspace` (cdamux) pass

## Out of scope

- The queue for jobs behind a held lock (#549)
- Killing a live holder automatically
