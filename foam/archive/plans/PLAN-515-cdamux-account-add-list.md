# PLAN-515 — feat(cdamux): account add|list prepares an account dir and wires hooks

- **Status**: draft
- **PRD**: [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]]
- **GitHub**: [#515](https://github.com/chatondearu/ai-dev-kit/issues/515)
- **Date**: 2026-12-09
- **Blocked by**: [#514](https://github.com/chatondearu/ai-dev-kit/issues/514) (config shape, resolver and agent-doc field come from there)

## Summary

`cdamux account add <label> <dir>` turns an empty dir into a usable Claude account dir: shared files linked from the primary config dir, cdamux hooks wired, label registered; it prints the login command for the user to run. `cdamux account list` shows what is declared.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-019-worker-permission-boundary|ADR-019]] | The worker boundary is never widened; reuse the account resolver of #514 |
| [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]] | cdamux never runs a login, reads or copies credentials |

## Scope

### In scope

- `account add`: create the dir, symlink `skills/`, `CLAUDE.md`, `settings.json`, `agents/` from the caller's `CLAUDE_CONFIG_DIR` (else `~/.claude`) without overwriting, run the hooks wiring for that dir (PLAN-213 `cdamux-hooks wire claude`), write the label into the config
- Print `CLAUDE_CONFIG_DIR=<dir> claude /login`; never run it
- `account list`: label, dir, default marker, logged-in presence check (no secret read)
- Idempotent; a label already pointing elsewhere is refused

### Out of scope

- Everything else in PRD-513 (other children), login, failover

## Test plan

- [x] Temp dirs only (never the live config dir): `account.rs` tests pass explicit primary / config paths
- [x] Links created, existing files kept, second run is a no-op
- [x] Hooks wired in the account dir (real `cdamux-hooks`, needs `jq`)
- [x] Conflicting label refused; `list` output stable

## Verification

- [x] `cargo test` for the touched crates and `bash scripts/verify.sh`
