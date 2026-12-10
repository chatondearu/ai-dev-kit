# PRD-533 — node-free kit hooks (`cda-hook`)

- **Status**: approved
- **GitHub**: epic [#533](https://github.com/chatondearu/ai-dev-kit/issues/533)
- **Date**: 2026-12-10
- **Tags**: #product #tooling #cdamux #security

## Problem

Every kit hook and worker guard runs on `node`. On 2026-12-10 `orch.sh` for a
neomind issue refused to start `claude` because `node` was not on the global
cdamux orchestrator PATH: `orch_agent_settings` requires `command -v node`
(`skills/core/cda-dev/scripts/lib/agents.sh` ~L272). Kit dependencies must come
from the kit Nix package, never from the project toolchain
([[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] amendment
2026-12-10, rule 5).

node runs today in 11 places: five cda-kiss hooks (`install.sh` via
`hooks/with-node.sh`, bare `node` for Cursor and Antigravity), six cdamux hooks
(`cdamux/nix/package.nix` bundles a node symlink; the sandbox broker spawns
`node status.js`), four guards embedded in cdamux (`worker-push-guard.mjs` in two
identical copies, codex guard, agy hook, opencode plugin; `__NODE__` in both
`worker-settings.json` templates), and orch.sh.

## Goals

- [ ] No hook, guard or orch.sh path calls `node`
- [ ] A host without node runs kiss hooks, cdamux hooks and guarded workers
- [ ] Guards stay fail closed with the same allow/deny table (ADR-019)

## Non-goals

- `cda-floorplan` (a node skill by design) and `cdamux/web/static` (browser JS)
- Changing guard semantics or the ADR-019 allowlist
- Prebuilt release binaries (no GitHub Actions in this repo)
- Removing `nodejs` from the kit dev shell

## Decisions (owner, 2026-12-10)

| Q | Decision |
| - | -------- |
| Q1a | One standalone binary `cda-hook`, a new crate in the cdamux workspace, no tmux/TUI deps. Shipped by the kit Nix package (`nix build .#cda-hook`) and inside the cdamux package; callers use its absolute path |
| Q2a | `install.sh`: `cda-hook` from PATH, else `cargo build --release` once into the kit state dir; no binary → kiss hooks not wired, one warning line (fail-open as today) |
| Q3a | opencode plugins stay thin JS (opencode's own runtime) and spawn `cda-hook`; no logic left in JS |

Why a standalone binary and not `cdamux hook`: kiss hooks are on for every user
through plain `install.sh`, while cdamux is opt-in.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Global orchestrator with no node on PATH | `orch.sh` renders settings with `<abs>/cda-hook push-guard …` and starts a guarded worker |
| Operator on a host without node | kiss hooks inject the ruleset and routing; cdamux status/session-start hooks fire |
| Non-Nix macOS user | `install.sh` builds `cda-hook` once with cargo, or warns and skips kiss hooks |
| opencode worker | The plugin spawns `cda-hook push-guard`; deny/allow unchanged |

## Requirements

### Functional

- [ ] #534 (P0) — crate `cda-hook`; `push-guard`, `codex-guard`, `agy-hook` ports; `__NODE__` out of both templates; cdamux `node_bin()` → `cda_hook_bin()`; orch.sh needs `cda-hook`, not node; opencode worker plugin thin
- [ ] #535 — `status`, `session-start`, `ledger`, `subagent <client>` ports; `cdamux-hooks wire` and the sandbox broker call `cda-hook`; package drops node
- [ ] #536 — `kiss <activate|subagent|mode-tracker|grok-pretool>` ports; `ROUTING` / `ORCH_ROUTING` move to Rust; `install.sh` Q2a; `kiss.mjs` thin; `with-node.sh` removed

### Non-functional

- [ ] Every existing hook/guard test case has a passing equivalent against `cda-hook`
- [ ] Startup cost of one hook call ≤ the node version (no runtime file scans beyond what the JS did)
- [ ] Missing `cda-hook` for a guard → refuse (fail closed); for kiss → skip with a warning (fail open)
- [ ] Tests use temp `HOME` / `CLAUDE_CONFIG_DIR` / `CURSOR_HOME` / `XDG_CONFIG_HOME` and throwaway tmux servers
- [ ] English artifacts; Conventional Commits; `bash scripts/verify.sh` + `cargo test --workspace`

## Children

| Issue | Scope | Plan | Blocked by |
| ----- | ----- | ---- | ---------- |
| [#534](https://github.com/chatondearu/ai-dev-kit/issues/534) (P0) | crate + worker guards; orch.sh node-free | [[../plans/PLAN-534-cda-hook-worker-guards|PLAN-534]] | — |
| [#535](https://github.com/chatondearu/ai-dev-kit/issues/535) | cdamux session hooks | [[../plans/PLAN-535-cda-hook-cdamux-hooks|PLAN-535]] | #534 |
| [#536](https://github.com/chatondearu/ai-dev-kit/issues/536) | kiss hooks + install.sh | [[../plans/PLAN-536-cda-hook-kiss-hooks|PLAN-536]] | #534 |

#534 is the dispatch frontier. #535 and #536 can run in parallel once the crate
exists; they touch different hook sets and different installers.

## Related project memory

- ADRs: [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] (amendment rule 5), [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (guards, one template two renderers), [[../foam/decisions/ADR-007-cdamux-session-hierarchy|ADR-007]] (cdamux hooks opt-in), [[../foam/decisions/ADR-003-cda-aitools|ADR-003]], [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]]
- Sibling: [[PRD-530-toolchain-policy-and-worktree-trust|PRD-530]] (toolchain policy, worktree trust)
- Prior: #460 (guard mode `0444`), #445 (Cursor turn hooks)

## Open questions

None. Q1–Q3 decided by the owner on 2026-12-10.

## Success metrics

- `orch.sh` on the global orchestrator starts a guarded worker with node absent
- `nix build .#cdamux` closure has no nodejs
- `git grep -w node` in hooks, guards, templates and `install.sh` wiring returns nothing but docs

## Implementation pointer

Plans: `plans/PLAN-534-cda-hook-worker-guards.md`, `plans/PLAN-535-cda-hook-cdamux-hooks.md`, `plans/PLAN-536-cda-hook-kiss-hooks.md`.
