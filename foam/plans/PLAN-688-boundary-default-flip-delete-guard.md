# PLAN-688 — Sandbox by default, delete the text guard and `--unguarded`

- **Status**: draft (starts after #685, #686, #687 are merged)
- **PRD**: [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 4]]
- **Card**: [[../board/688-boundary-default-flip-delete-guard|688]] · **GitHub**: [#688](https://github.com/chatondearu/ai-dev-kit/issues/688)
- **Blocked by**: #685 (merged), #686, #687. Not gated on #741: live checks run in the final QA ([[PLAN-674-effect-based-boundary|PLAN-674 § Final QA at plan end]], owner decision 2026-12-19)
- **Date**: 2026-12-19

## Summary

Make `--guard=sandbox` the default for every client, keep `--guard=text` as a one-release opt-in, and delete the guard code that the sandbox replaces. Closes #667 and #615 (instances of the problem removed).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | Text guard off by default; `codex_guard.rs`, `agy_hook.rs` guard logic, `--unguarded` deleted |
| [[../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Superseded in #689, not here; "no relay, tailnet token" stays true |
| [[../decisions/ADR-027-event-log-source-of-truth\|ADR-027]] | Deny decisions are `tool.call` events (ADR-028 § 5) journaled through the event log once #673 is merged: decision and rule id, no bodies; a `hooks.log` line until then (ADR-029 covers `task.*` only, not these) |

## Scope

### In scope

- `Guard::default()` becomes `Sandbox`; `--guard=text` stays.
- Delete `--unguarded` (CLI flag, `[agents.<id>] unguarded`, `effective_unguarded`, `worker_boundary_refusal` text, agent-doc field handling for restore of old docs: ignore the field on read).
- Delete `codex_guard.rs` and the `agy_hook.rs` guard logic.
- Delete the `push_guard.rs` text grammar and its fixtures; rewrite as sandbox tests (a macOS escape test already exists from #685: extend, do not duplicate) what still guards a behaviour.
- Deny decisions as `tool.call` events (append path of #673 if merged, else `hooks.log`). Adapter-side refusal cleanup stays with [#697](https://github.com/chatondearu/ai-dev-kit/issues/697) (`worker_boundary_refusal` and `GUARDED_CLIENTS` move to the adapter): coordinate the order, whichever merges second rebases, and do not delete `worker_boundary_refusal` twice.

### Out of scope

ADR statuses and doc pages (#689); `AgentAdapter` trait; changing the sandbox plan itself.

## Open point to decide first (in this plan, before code)

Scope of `--guard=text` once the `push_guard.rs` grammar is deleted. Recommended: `--guard=text` keeps only the pieces that live outside the grammar (the allowlist hooks per client and the Claude settings deny rules) and no `push_guard.rs` grammar; the grammar fixtures go with it. If that cannot be done without keeping the grammar, say so and keep a minimal subset behind the flag, with the deletion date in the PR. Record the choice here and ask the owner only if it changes the "one release" promise of ADR-028.

## Technical approach

- One commit per concern: default flip with tests green first, then each deletion with its fixtures, so a revert is small.
- Before deleting a fixture, grep for the behaviour it protects: keep it only when the sandbox does not already cover it.
- Grep every caller of `unguarded` and `worker_boundary_refusal` first; `cdamux/AGENTS.md` and `doc/configuration.md` mention them, but doc edits are #689.
- Restore of agents recorded as `unguarded: true` must not crash: ignore the field.

## Tasks

- [ ] Resolve the open point above; record it in this file.
- [ ] Test (red): a Cursor, opencode and Antigravity worker spawn without `--unguarded`; `grep` with backticks, a `sed` chain and `git log` are not refused.
- [ ] Flip the default; keep `--guard=text`.
- [ ] Delete `--unguarded` and its config key.
- [ ] Delete `codex_guard.rs`, `agy_hook.rs` guard logic, the `push_guard.rs` grammar and fixtures.
- [ ] Deny decisions as `tool.call` events or `hooks.log`.
- [ ] Close #667 and #615 with a comment naming the PR.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A sandbox misconfiguration blocks all clients at once | Flip after #686 and #687 merge (live checks wait for the final QA, PLAN-674); `--guard=text` as escape for one release |
| Linux host without user namespaces cannot run any worker | #686 detection gives an actionable `ask`; `--guard=text` remains |
| Old agent docs carry `unguarded: true` | Field ignored on read; test restores one |

## Test plan

- [ ] `cargo test -p cdamux-core` and `-p cda-hook` green after each deletion.
- [ ] Sandbox escape test (macOS) runs for every client with the new default.

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] `grep -rn "unguarded" cdamux/crates` returns nothing except the ignore-on-read line
