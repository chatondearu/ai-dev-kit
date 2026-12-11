# PLAN-535 — refactor(cdamux): port cdamux session hooks to cda-hook

- **Status**: in-review
- **PRD**: [[../prd/PRD-533-node-free-kit-hooks|PRD-533]]
- **GitHub**: [#535](https://github.com/chatondearu/ai-dev-kit/issues/535) (epic #533)
- **Date**: 2026-12-10
- **Blocked by**: #534 (crate `cda-hook`)

## Summary

Port the six cdamux hooks to `cda-hook` subcommands, wire them by absolute path
from `cdamux-hooks`, make the sandbox broker call the binary, and drop node from
the cdamux package.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-007-cdamux-session-hierarchy|ADR-007]] | Hooks stay opt-in (`install.sh --cdamux-hooks`, `cda.aitools.cdamux.hooks.enable`); tests use a throwaway tmux server |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Same agent state writes (status, host, ids) |
| [[../foam/decisions/ADR-009-cdamux-session-restore-registry|ADR-009]] | `session-start` still records the conversation id for non-Claude clients |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | Cursor guard call in `status` stays fail closed |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `cda-hook status` (`status.js`, 304 L), `session-start` (34 L), `ledger` (467 L), `subagent <claude|cursor>` (35 + 39 L): same stdin/stdout contracts, env (`CDAMUX_AGENT_ID`, `CDAMUX_HOME`, …) and fail-open/closed behaviour per event
- Cursor guard inside `status`: call the #534 push-guard code in-process
- `opencode-subagent.js` (65 L) → thin plugin spawning `cda-hook subagent opencode` (Q3a)
- `cdamux/hooks/cdamux-hooks`: write `<abs cda-hook> <name>` for Claude, Codex, Grok, Cursor, Antigravity (packaged + checkout modes); keep the `[ -z "$CDAMUX_AGENT_ID" ] ||` PreToolUse prefix
- `sandbox_broker.rs` / `worker broker-hook`: run `cda-hook <name>` instead of `cfg.node <hooks_dir>/<x>.js`
- `cdamux/nix/package.nix`: drop `nodejs`, the node symlink and the `hooks/*.js` copy
- Port `cdamux/hooks/test.sh` (816 L) and `test-wire.sh` (103 L): keep the shell harness, point it at `cda-hook`, or move cases to Rust tests; delete the JS hooks after
- Docs: `cdamux/docs/subagents.md`, `cdamux/docs/client-parity.md`, `aitools/README.md`

### Out of scope

- kiss hooks (#536); worker guards (#534)
- New hook events or behaviour

## Technical approach

Snapshot-style tests: feed each recorded stdin payload from `test.sh` into both
the JS hook and `cda-hook`, compare stdout and the resulting state files under a
temp `CDAMUX_HOME`; then delete the JS side. `ledger` is the largest port: keep
its file format byte-identical so existing ledgers keep loading.

## Tasks

- [x] `session-start`, `subagent claude|cursor` ports + tests
- [x] `status` port incl. Cursor guard + tests (guard judged in-process, 4 s timeout → deny)
- [x] `ledger` port (hand-ordered ledger / hook-log lines; `digest_line` checked against
  `hooks/digest-line.cases.json`; the `test.sh` ledger cases kept)
- [x] opencode thin plugin
- [x] `cdamux-hooks wire` + `test-wire.sh` (checkout mode skips an older `cda-hook`); broker
- [x] Package without node; delete JS hooks; docs

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A hook that used to fail open now fails closed (blocks sessions) | Per-event exit-code table copied from the JS and tested |
| Ledger format drift | Byte-compare on fixtures |
| Installed configs on hosts still point at `.js` paths | `cdamux-hooks wire` rewrites them; activation oneshot re-runs on switch |

## Test plan

- [x] Every `test.sh` / `test-wire.sh` case green against `cda-hook` (a node stub fails
  the run if called)
- [x] Wired configs contain no `node` / `.js` (opencode plugin file excepted)
- [x] Claude session-start + status fire with node absent (throwaway tmux:
  `delivery_tmux.rs`)
- [ ] `nix path-info -r .#cdamux` has no nodejs — closure query refused by the worker
  guard; `nix build .#cdamux` passes and `package.nix` has no `nodejs` input (maintainer
  to confirm)

## Verification

- [x] `cargo test --workspace` (cdamux), `bash scripts/verify.sh`, `nix build .#cdamux`
