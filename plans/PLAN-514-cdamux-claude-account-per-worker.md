# PLAN-514 — feat(cdamux): run a Claude worker on a chosen account

- **Status**: draft
- **PRD**: [[../prd/PRD-513-cdamux-agent-accounts|PRD-513]]
- **GitHub**: [#514](https://github.com/chatondearu/ai-dev-kit/issues/514)
- **Date**: 2026-12-09

## Summary

Tracer bullet of PRD-513: an account is a Claude config dir. `[agents.claude.accounts]`
maps labels to dirs, `--account` (or the caller's account, or the default) picks one, the
worker command gets `CLAUDE_CONFIG_DIR=<dir>` after the ADR-019 boundary is rendered, and
the account is stored on the agent state doc so `cdamux restore` relaunches on it.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | The client stays `claude`: `with_worker_permissions` must still render and apply the boundary. An account dir must not widen the worker allowlist. Record the decision on account settings as an amendment |
| [[../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] | A worker inherits from its caller unless overridden: same rule for the account |
| [[../foam/decisions/ADR-009-cdamux-session-restore-registry|ADR-009]] | Restore must reproduce the launch; old registries and state docs still load |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Config: `accounts` (label → dir) and `default` on the Claude `AgentEntry` (`lib.rs`), `~` expanded; example in `config/cdamux.example.toml`
- `--account <label>` on `cdamux spawn` and `cdamux worker spawn` (`cdamux-cli/src/main.rs`), carried in `WorkerSpawnRequest`
- Resolution: flag → caller's account (from the caller's agent doc) → configured default → none
- `spawn_worker` (`worker.rs`): after `with_worker_permissions`, prefix `env CLAUDE_CONFIG_DIR=<quoted dir>` for Claude workers with an account
- Refuse unknown label or missing dir before any tmux/worktree work
- Agent state doc gets `account` (next to `web`, `unguarded`, `launch_flags`); `restore.rs` `guarded` re-applies it
- How the account dir's `settings.json` merges with the rendered `--settings`: check against Claude Code's settings precedence; if user-level allow rules there can widen the worker allowlist, neutralise or refuse, and write an ADR-019 amendment either way
- Interactive `cdamux spawn` (non-worker sessions) honours `--account` too

### Out of scope

- `cdamux account add|list` (#515), UI (#516), Codex (#517)
- Wiring hooks into the account dir (#515): until then, document that the dir needs `cdamux-hooks wire claude` run with that `CLAUDE_CONFIG_DIR`
- Login, credentials, failover

## Technical approach

`AgentEntry` gains `accounts: BTreeMap<String, PathBuf>` and `default_account: Option<String>` (TOML key `default` inside `[agents.claude.accounts]` or a sibling key: pick the shape that reads clearest in `cdamux.example.toml` and keep it). A small resolver in `cdamux-core` returns `Option<(label, dir)>` or an error; `spawn_worker` and the interactive spawn call it once. The env prefix is applied to the final command string, outside the boundary rendering, so boundary tests keep their exact expected strings when no account is set.

## Tasks

- [ ] Config types + parsing + example config
- [ ] Resolver (flag, inheritance, default) with unit tests
- [ ] CLI flags on `spawn` / `worker spawn`, plumbed through
- [ ] Command prefix in `spawn_worker` (+ interactive spawn)
- [ ] `account` on the agent doc; restore re-applies it
- [ ] Settings-merge check + ADR-019 amendment
- [ ] Docs: `cdamux/README.md` or `docs/client-parity.md` row, example config

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Account dir allow rules widen the boundary | Verify precedence; neutralise or refuse; test that a permissive account `settings.json` does not add an allowed tool |
| Restore on the wrong account loses the conversation | Store the label and the resolved dir; refuse restore if the label is gone, with the reason |
| Quoting of dirs with spaces | Use the existing `shell_single_quote` |

## Test plan

- [ ] No accounts configured: spawn command byte-identical to today
- [ ] `--account perso`: command starts with `env CLAUDE_CONFIG_DIR='<dir>'` and still carries the boundary flags
- [ ] Child worker inherits the caller's account; `--account` overrides
- [ ] Unknown label / missing dir refused, nothing spawned
- [ ] Restore of a worker with an account re-applies it; old doc without `account` restores as today
- [ ] Permissive account `settings.json` does not widen the worker allowlist (or the account is refused)

## Verification

- [ ] `cargo test -p cdamux-core -p cdamux-cli` and `bash scripts/verify.sh` (known unrelated failure: `test_merge_lock_reconcile.sh` on main)
- [ ] ADR-019 amendment written
