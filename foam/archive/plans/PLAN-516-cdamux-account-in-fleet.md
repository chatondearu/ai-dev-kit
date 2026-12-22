# PLAN-516 — feat(cdamux): show and pick a worker's account in Fleet and New session

- **Status**: in-review
- **PRD**: [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]]
- **GitHub**: [#516](https://github.com/chatondearu/ai-dev-kit/issues/516)
- **Date**: 2026-12-09
- **Blocked by**: [#514](https://github.com/chatondearu/ai-dev-kit/issues/514) (config shape, resolver and agent-doc field come from there)

## Summary

Fleet (TUI and web) shows the account label of each Claude worker; the New session modal offers an account dropdown that passes `--account`. Nothing shows when no accounts are configured.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-019-worker-permission-boundary|ADR-019]] | The worker boundary is never widened; reuse the account resolver of #514 |
| [[../../prd/PRD-513-cdamux-agent-accounts|PRD-513]] | cdamux never runs a login, reads or copies credentials |

## Scope

### In scope

- Fleet TUI row and web Fleet: account label from the agent doc
- New session modal (`spawn_modal.rs`): account dropdown, default preselected (the web modal is N/A: no web New session form exists, `cdamuxd` has no spawn endpoint)
- Hidden when no accounts are configured

### Out of scope

- Everything else in PRD-513 (other children), login, failover

## Test plan

- [x] Rendering with and without accounts (an account alone adds no Review header)
- [x] The modal's choice reaches the spawn as `--account` (`spawn_command`)

## Verification

- [x] `cargo test` for the touched crates and `bash scripts/verify.sh`
