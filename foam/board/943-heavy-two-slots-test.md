---
title: "test(cdamux): heavy_cli two_slots_let_two_gates_overlap fails on main"
status: in-progress
priority: P1
github_issue: 943
updated: 2026-12-22
---

## Goal

Make `heavy_cli::two_slots_let_two_gates_overlap`
(`cdamux/crates/cdamux-cli/tests/heavy_cli.rs:183`, "both gates hold a slot at once")
pass reliably. It is red on `main`, so it blocks the verify gate of every orch / pr-fix run.

Issue: #943

## Evidence

- Fails alone, on PRs that touch no heavy code: #923 and #942 runs, 2026-12-22.
- Not reproduced here (read-only diagnosis; cargo was not allowed to run).

## Hypotheses (unverified)

The test spawns two `cdamux verify --level gate` (`sleep 1`) with `ORCH_HEAVY_SLOTS=2` and
polls every 25 ms (10 s cap) for two `slot-*/pid` files at once. From
`cdamux-core/src/heavy.rs`:

1. Overlap window too short: each gate holds its slot about 1 s; process start and a `ps`
   spawn per `pid_live` call eat into it under load, and the poll misses the overlap.
2. Symmetric drop in `try_slot`: both processes create the same `slot-1.<pid>`, both see the
   live peer and drop; same on slot 2; both retry after `POLL` (50 ms) in lockstep, so the
   gates serialise.
3. `pid_live` shells out to `ps`; a missing or slow `ps` in the sandbox changes the timing.

Both gates run with stdout and stderr on `Stdio::null()`, so a failure leaves no evidence.

## Proposed fix

- Reproduce first: 20 runs in a loop on the host and in a worker; record the pass rate.
- Test: lengthen the gate (`sleep 3`); on failure print `ls heavy/` and the lock events of
  `events.jsonl`.
- If hypothesis 2 holds: tie-break by pid (higher pid drops) or add pid-derived jitter to the
  retry sleep, in `heavy.rs` and `lib/heavy-lock.sh` (one small test).
- If hypothesis 3 holds: read `/proc/<pid>/stat` on Linux, `ps` as fallback.

## Acceptance

- [ ] Test green 20 runs in a row, on the host and inside a worker
- [ ] The failure output shows the slot dir and lock events

Lane: fast (test-only unless hypothesis 2 or 3 is confirmed).
