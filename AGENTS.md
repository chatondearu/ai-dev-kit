# Agent guide

<!-- agents-setup:managed -->
## Workflow

1. Follow the foam protocol (`cda-foam`): read `foam/index.md`, search ADRs/PRDs/plans and GitHub issues/PRs, confront the proposal.
2. Chat feature/fix → `cda-dev` intake (`cda-dev/prompts/intake.md`); trivial fix (typo, one file ~20 lines): branch → commit → PR. Routing: `cdamux/crates/cda-hook/src/kiss.rs`.
3. Single-PR work: a `foam/board` card with `## Goal` and `## Acceptance` (or `## Done when`) is the contract; PRD + plan (`foam/prd/`, `foam/plans/`) only for multi-PR work or an architecture decision.
4. After shipping: update foam and this file. `cdamux board reconcile` archives finished plans and PRDs (`foam/archive/`, ADR-025).

<!-- /agents-setup:managed -->

## Memory (foam)

`foam/index.md` (map) · `foam/decisions/` ADRs · `foam/prd/` · `foam/plans/` · `foam/board/` (ADR-016). Skills: `skills/README.md`.

## This repo

The ai-dev-kit: skills in `skills/<category>/<name>/`, linked by `install.sh`. `cdamux/` (Rust, ADR-004): see `cdamux/AGENTS.md`. Docs only in `doc/`, `foam/`. Detail, nix rules, gotchas: `doc/maintainer-notes.md`.

- No `nix develop` by default (skill `nix-develop-shell`, ADR-013).
- Never run `install.sh` on the real config from tests or workers: override `HOME`, `CLAUDE_CONFIG_DIR`, `CURSOR_HOME`, `XDG_CONFIG_HOME`.
- Kiss hooks run every session: local-only, fail-open, fast.
- Workers never merge; never force-push main.

orch: allow-no-checks

verify: bash scripts/verify.sh
