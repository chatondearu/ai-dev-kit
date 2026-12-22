# PLAN-905 — `cdamux run cleanup` and `cdamux run --mode headless`

- **Status**: draft
- **PRD**: [[../../prd/PRD-681-orch-parity-shim|PRD-681]]
- **GitHub**: [#905](https://github.com/chatondearu/ai-dev-kit/issues/905) (blocks #760)
- **Date**: 2026-12-21

## Summary

Add the two commands that the `orch-cleanup.sh` and `headless.sh` shims need.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | Decision 8 names both commands; test first; exit codes kept |
| [[../../decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrapping |

## Technical approach

`cdamux-cli/src/main.rs`: `RunCommands::Cleanup`; `--mode headless` next to `pr-fix`. Reuse `run_loop.rs`, `verify.rs`, `launch.rs`; cleanup touches only `<repo>/.orch/worktrees`, dry-run by default. Headless writes `<repo>/.orch/headless/prompt.md`.

## Tasks

- [x] `run cleanup` with translated `test_orch_cleanup.sh`
- [x] `run --mode headless` (`--prompt`, `--prompt-file`, `--max-iter`, `--dry-run`)
- [x] Decide what `headless.sh --sandbox` maps to: refused with exit 2; the client's own sandbox flags go in `--agent` (the bwrap wrapper is not ported)

## Test plan

- [x] Dry-run removes nothing; non-worktree entries skipped; stub-agent headless run with a hard timeout.

## Verification

- [x] `bash scripts/verify.sh`
