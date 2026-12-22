# PLAN-517 — feat(cdamux): Codex account per worker

- **Status**: draft
- **PRD**: [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]]
- **GitHub**: [#517](https://github.com/chatondearu/ai-dev-kit/issues/517)
- **Date**: 2026-12-09
- **Blocked by**: [#514](https://github.com/chatondearu/ai-dev-kit/issues/514) (config shape, resolver and agent-doc field come from there)

## Summary

Codex workers already run on their own `CODEX_HOME` and cdamux links the user's `auth.json` into it. With `[agents.codex.accounts]` (label → Codex home), link the chosen account's `auth.json` instead.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-019-worker-permission-boundary|ADR-019]] | The worker boundary is never widened; reuse the account resolver of #514 |
| [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]] | cdamux never runs a login, reads or copies credentials |

## Scope

### In scope

- Config `[agents.codex.accounts]` + default; `--account` and inheritance as in #514
- `with_codex_boundary`: link the chosen account's `auth.json`; an account without a file login (`auth.json`, e.g. keyring-only) is refused at spawn with a clear message (today the link is silently skipped and the worker asks to log in)
- Account recorded on the agent doc and re-applied by restore

### Out of scope

- Everything else in PRD-513 (other children), login, failover

## Test plan

- [ ] Link target per account; no account = today's link
- [ ] Unknown label refused
- [ ] Restore keeps the account

## Verification

- [ ] `cargo test` for the touched crates and `bash scripts/verify.sh`
