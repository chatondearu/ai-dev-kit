# PLAN-688 — Sandbox by default, delete the text guard and `--unguarded`

- **Status**: draft (starts after #685, #686, #687 are merged)
- **PRD**: [[../../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 4]]
- **Card**: [[../../board/688-boundary-default-flip-delete-guard|688]]
- **GitHub**: [#688](https://github.com/chatondearu/ai-dev-kit/issues/688)
- **Blocked by**: #685 (merged), #686, #687. Not gated on #741: live checks run in the final QA ([[PLAN-674-effect-based-boundary|PLAN-674 § Final QA at plan end]], owner decision 2026-12-19)
- **Date**: 2026-12-19

## Summary

Make `--guard=sandbox` the default for every client, keep `--guard=text` as a one-release opt-in, and delete the guard code that the sandbox replaces. Closes #667 and #615 (instances of the problem removed).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | Text guard off by default; `codex_guard.rs`, `agy_hook.rs` guard logic, `--unguarded` deleted |
| [[../../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Superseded in #689, not here; "no relay, tailnet token" stays true |
| [[../../decisions/ADR-027-event-log-source-of-truth\|ADR-027]] | Deny decisions are `tool.call` events (ADR-028 § 5) journaled through the event log once #673 is merged: decision and rule id, no bodies; a `hooks.log` line until then (ADR-029 covers `task.*` only, not these) |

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

### Decision (2026-12-20, worker of #688)

The `push_guard.rs` grammar cannot be deleted in this slice: `cda-hook push-guard` is still the boundary of every `orch.sh` worker (`skills/core/cda-dev/scripts/lib/agents.sh` renders it, and this very harness runs under it, ADR-002/019), and of Claude under `--guard=text`. Following the plan's own fallback, `--guard=text` keeps a minimal subset and is Claude-only:

- Kept: `push_guard.rs` and the helpers it shares with the Fluffmind rules (moved to `rules.rs`), the Claude settings allowlist and deny rules. Deletion date: with `orch.sh` leaving the text guard (ADR-028 follow-up), not before; `--guard=text` itself is the one-release promise of ADR-028 and is unchanged.
- Deleted: `codex_guard.rs`, `agy_hook.rs`, the Cursor best-effort guard (`worker_denial` in `status.rs`, `<host>.guard.json`), the guard hook of Codex, Grok, OpenCode and Antigravity workers, `--unguarded`, `[agents.<id>] unguarded`, `worker_boundary_refusal`. `--guard=text` on another client than Claude is refused with the way out (`--guard=sandbox`).
- Sandbox Claude: no hook and no allowlist; settings allow every shell command but the 15 deny patterns (+ secret-dir read denies) in permission mode `dontAsk`. Non-Claude clients get the same rules where they take Claude-syntax rules (Grok, Antigravity); OpenCode keeps a tool-set gate (web tools only with `--web`, unknown tools denied).
- `--from-wip` needs `--guard=text`: the sandbox cannot read the patch under `$CDAMUX_HOME` (follow-up: make the patch readable in the sandbox).
- The Fluffmind K3 mapped-folder guard no longer covers Codex, Grok, OpenCode and Antigravity (their hook is gone); the repo's `mapped-folder` PR check stays the boundary, as the module doc says. Still covered: Claude under `--guard=text`.

## Technical approach

- One commit per concern: default flip with tests green first, then each deletion with its fixtures, so a revert is small.
- Before deleting a fixture, grep for the behaviour it protects: keep it only when the sandbox does not already cover it.
- Grep every caller of `unguarded` and `worker_boundary_refusal` first; `cdamux/AGENTS.md` and `doc/configuration.md` mention them, but doc edits are #689.
- Restore of agents recorded as `unguarded: true` must not crash: ignore the field.

## Tasks

- [x] Resolve the open point above; record it in this file.
- [x] Test (red): a Cursor, opencode and Antigravity worker spawn without `--unguarded`; `grep` with backticks, a `sed` chain and `git log` are not refused (`sandbox_settings_allow_every_shell_command_and_no_hook`, the OpenCode plugin check, the Antigravity settings check, `sandbox_refusal_needs_a_boundary_plan_and_no_flag_opt_out_exists`).
- [x] Flip the default; keep `--guard=text` (Claude only).
- [x] Delete `--unguarded` and its config key (old key ignored on read, tested in `lib.rs`).
- [x] Delete `codex_guard.rs`, `agy_hook.rs` guard logic and fixtures; the `push_guard.rs` grammar stays (see the decision above).
- [ ] Deny decisions as `tool.call` events or `hooks.log`: not done. Under the sandbox the denials are the kernel's and the client's own deny rules, which cdamux does not see; journaling them needs a client hook. Follow-up.
- [ ] Close #667 and #615 with a comment naming the PR (the PR body carries `Closes`).

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A sandbox misconfiguration blocks all clients at once | Flip after #686 and #687 merge (live checks wait for the final QA, PLAN-674); `--guard=text` as escape for one release |
| Linux host without user namespaces cannot run any worker | #686 detection gives an actionable `ask`; `--guard=text` remains |
| Old agent docs carry `unguarded: true` | Field ignored on read; test restores one |

## Test plan

- [x] `cargo test -p cdamux-core` and `-p cda-hook` green after each deletion (one pre-existing failure: `worker_archive::tests::refuses_each_unsafe_case_then_removes_and_keeps_the_branch`, unrelated).
- [x] Sandbox escape test (macOS) runs for every client with the new default (`sandbox_guard_escapes_fail_for_every_client`).

## Verification

- [ ] `bash scripts/verify.sh`
- [x] `grep -rn "unguarded" cdamux/crates` returns nothing except the ignore-on-read lines (the config key test in `lib.rs`, the old agent doc test in `restore.rs`)
