# PLAN — network git fails fast

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-flow-round-2|PRD worker flow round 2]] (7c)
- **Card**: [[../foam/board/git-fail-fast|git-fail-fast]] (blocked by worker-flow-parity: same guard and templates)
- **Date**: 2026-12-11

## Summary

A worker's push over HTTPS through the gh credential helper hung for 10 minutes with no
output. A network git command must end in bounded time and say what to fix.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary\|ADR-019]] | The push form does not change; `timeout` stays a refused wrapper for workers |
| [[../foam/decisions/ADR-016-foam-first-kanban\|ADR-016]] | Merge steps keep their lock; a timeout fails them, never skips them |

## Scope

### In scope

Worker environment, an HTTPS check in the push guard, the harness's own network git
(`lib/worktree.sh`, `lib/meta.sh`, `merge-lock.sh`, `foam-board.sh reconcile`),
`cdamux worker push|fetch` (`worker_git.rs`).

### Out of scope

Changing a remote URL. Fixing the credential helper itself.

## Technical approach

- Reproduce first: which process waits (the helper, a keyring prompt, the transfer).
- Both templates set `env`: `GIT_TERMINAL_PROMPT=0`, `GH_PROMPT_DISABLED=1`.
- A worker cannot wrap its push in `timeout`, so the guard checks first: when the push URL of
  `origin` is HTTPS, run `git credential fill` for that host with a 15 s limit, output
  discarded (it holds a token: never print or log it). On timeout or failure, refuse with:
  `HTTPS credential helper did not answer in 15 s: check "gh auth status", or ask the
  maintainer to move origin to SSH`.
- Harness scripts: one helper that sets `GIT_TERMINAL_PROMPT=0` and applies
  `timeout ${ORCH_GIT_TIMEOUT:-120}` when `timeout` exists (stock macOS has none).
- `worker_git.rs`: already sets `GIT_TERMINAL_PROMPT=0`; add the time limit to network calls.

## Tasks

- [ ] Reproduce, record the waiting process in this plan
- [ ] Test (red): a fake helper that sleeps makes the guard refuse in bounded time
- [ ] Guard check, template `env`
- [ ] Harness helper; Rust time limit
- [ ] ADR-019 note; `doc/configuration.md` troubleshooting line

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The guard prints a token | stdout discarded; test asserts the fake token is absent from all output |
| A large fetch is killed | 120 s default, overridable |
| The hang is in the transfer, not the helper | Reproduction first; if so, add `http.lowSpeedLimit` / `lowSpeedTime` in the same helper |

## Test plan

- [ ] Sleeping helper: refused in under 20 s, message shown
- [ ] Working helper: push allowed
- [ ] SSH remote: no check
- [ ] Harness helper times out on a sleeping remote command

## Verification

- [ ] `cargo test --workspace` (cdamux)
- [ ] `bash scripts/verify.sh`
