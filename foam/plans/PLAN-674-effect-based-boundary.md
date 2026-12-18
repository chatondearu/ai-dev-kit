# PLAN-674 — Effect-based, client-agnostic worker boundary

- **Status**: draft
- **PRD**: [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **GitHub**: [#674](https://github.com/chatondearu/ai-dev-kit/issues/674)
- **Date**: 2026-12-18

## Summary

Apply the cdamux sandbox (Seatbelt / bubblewrap + proxy + broker) to every client, stack native sandboxes inside it, keep network git behind `cdamux worker push|fetch|pr-create`, and switch the text guard off. Design: audit §5.2.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] | Sandbox for all clients; token and `gh` outside; ruleset as backstop; no `--unguarded` |
| [[../decisions/ADR-019-worker-permission-boundary|ADR-019]] | Superseded on merge; its "no relay, tailnet token" rules stay true |
| [[../decisions/ADR-017-worktree-build-cache-cleanup|ADR-017]] | Build caches stay in the sandbox write set |
| [[../decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] | No CLI refused for lack of a guard |

## Scope

### In scope

- `worker_sandbox.rs` plan for every client; native flags stacked (codex `--sandbox workspace-write`, Claude `sandbox.enabled`, Factory, Gemini).
- Deny patterns (~15); `--guard=text` for one release; delete `codex_guard.rs`, `agy_hook.rs` guard logic, `--unguarded`, the `push_guard.rs` text grammar and its fixtures.
- `tool.call` records with decision (hooks.log line until slice 1 lands).
- Worker prompts and `worker-settings.json`: allow writes to report / commit-message paths inside the sandbox write set (the 13 `Write` denials of audit §2.1).

### Out of scope

`AgentAdapter` trait; `--boundary t0|t1|t2` beyond the plan the sandbox needs.

## Technical approach

Generalise the Grok sandbox profile builder into a `BoundaryPlan` rendered per OS; `spawn.rs` wraps the client command in it. Replace the guard hook wiring by the deny-pattern set; keep `cdamux worker push|fetch|pr-create` as is for all clients.

## Tasks

- [ ] `BoundaryPlan` and Seatbelt / bwrap rendering for any client command.
- [ ] Wire spawn for claude, codex, grok, cursor, opencode, antigravity.
- [ ] Native sandbox flags stacked inside.
- [ ] Deny patterns; `--guard=text` flag; default off.
- [ ] Delete guard code, `--unguarded`, obsolete fixtures; add sandbox tests.
- [ ] Update `cdamux/docs/client-parity.md:123-125` and ADR references.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Sandbox too tight for a toolchain (nix, cargo caches) | Write set includes build caches; per-repo extension in config |
| Linux without user namespaces | Detect at spawn, fail with an actionable `ask`, no silent unsandboxed run |
| Network allowlist blocks registries | Allowlist from config, default includes the repo's package hosts |

## Test plan

- [ ] Per client: write outside the worktree fails; network outside the broker fails; `grep` with backticks and `git log` pass.
- [ ] A throwaway tmux server for spawn tests (`TMUX_TMPDIR`), never the live one.

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] ADR-028 accepted on merge; ADR-019 marked superseded; close #667 and #615
