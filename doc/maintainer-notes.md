# Maintainer notes

Detail moved out of the always-injected `AGENTS.md` (#676). Read it when you work on
the kit itself; `AGENTS.md` keeps only the pointers.

## Nix and toolchains

- **Default: no `nix develop`.** Host / activated Mise / direnv PATH first;
  `nix develop -c` only after a real `command not found` / wrong version, and at
  most once per batch (skill `nix-develop-shell`, ADR-013). Never wrap
  `git`/`gh`/OS tools because a `flake.nix` exists, and never open a fresh develop
  per `cargo`/`node`/`verify` call: that saturates disk under parallel agents.
- Mise may pin Node/Rust; the flake stays for packages, modules and the hermetic
  `devShell` fallback. Prefer `mise activate` / one `mise run`, not shims.
- New projects: `nix-direnv-setup`. Deployment / hosting decisions: ADR in `foam/decisions/`.

## Layout

This repo **is** the ai-dev-kit: skills under `skills/<category>/<name>/`, linked into
agents by `install.sh`. Index: `skills/README.md`. Ideology: `PHILOSOPHY.md`.
Operator docs: `doc/README.md`. External tools list: `docs/recommended.md` only. Do not
create `docs/superpowers/` or PRDs/plans outside `foam/prd/` / `foam/plans/`
(`foam/product/documentation-layout.md`). A `foam/board` card is the contract of single-PR
work; `cdamux board reconcile` archives finished plans and PRDs under `foam/archive/`
(ADR-025; a plan with no `**GitHub**` line is archived by hand). No `foam/features/`, no
bash harness: orchestration is `cdamux`.
`scripts/check-final-layout.sh` (run by verify) keeps that layout.

One rule, one place (`scripts/check-kit-rules.mjs`, run by verify): a missing review verdict
is `error`; a worker catches up by rebase, never a merge; multi-line commit or PR text goes
in a file, not a heredoc; skills write `<skills>/<name>/…`, not one agent's skills path;
generic prompts name no toolchain's test command; a writer reviews its own diff once, never
"until clean"; the retro asks nothing a sandboxed worker cannot do. What blocks a review and
in which round lives in `skills/quality/cda-review/SKILL.md` (§ Blocking points, § Rounds).

**cdamux** (Rust agent/tmux orchestrator, ADR-004): in-tree at `cdamux/` until v0; see
`cdamux/AGENTS.md` and `cdamux/docs/research.md`. Nix package: `nix build .#cdamux`
(opt-in `cda.aitools.cdamux.*`, `aitools/README.md`). Interactive session:
`cdamux orch new` + skill `cda-orchestrator` (one-shot runs: `cdamux run`). One orchestrator for all
projects: `cdamux orch new --global`, dispatch with `cdamux worker spawn --repo <path|project>`,
nest a project orchestrator with `orch new --child --path …`; live workers capped by
`[orchestrator].max_workers` (ADR-015). Token workflow: `worker spawn --tier
small|medium|large|xxl` (ADR-010, ADR-024), `worker reap` for finished workers (ADR-011),
a new conversation for the same orchestrator with `cdamux restart <session> --fresh`,
never kill + `orch new --global` (ADR-009); `done` wakes are coalesced and `report` never
wakes alone (ADR-018).

Experimental opt-in companion: `aitools/` (`cda.aitools` Nix modules, ADR-003). Never
enabled by `install.sh`. Relocatable root: `CDA_AITOOLS_HOME`.

**Ops tooling: CLI first.** Prefer official CLIs (e.g. `coolify` via
`nix build .#coolify-cli` / `cda.aitools.coolify`) over wiring MCP servers for the same
job. Plugin: `cursor/plugins/local/coolify-ops/`.

## Verify

Host / activated Mise PATH first (`mise.toml` + `.envrc` `mise env`), not Mise shims.
One outer `mise run verify` / `mise exec` when pins are needed. Do **not** wrap kit or
`cdamux/` cargo/node commands in `nix develop -c`.

```bash
# once per machine: mise trust && mise install
bash scripts/verify.sh   # or: mise run verify
# last resort only: nix develop -c bash scripts/verify.sh
```

## Gotchas

- Never run `install.sh` against the real user config from a test or a worker: override
  `HOME`, `CLAUDE_CONFIG_DIR`, `CURSOR_HOME`, `XDG_CONFIG_HOME` with temp dirs. The live
  Claude config on the maintainer's machine is `CLAUDE_CONFIG_DIR=/cda/.claude`.
- The kiss hooks run on every session: keep them local-only, fail-open, fast.
- cdamux session hierarchy (ADR-007): `install.sh --cdamux-hooks` (or Nix
  `cda.aitools.cdamux.hooks.enable`) is opt-in; plain `install.sh` never wires it. Tests
  that start tmux use a throwaway server (`TMUX_TMPDIR` temp dir + `-L <name>`),
  never the live one.
- AFK Ready pickup: `cdamux run --watch` + optional `cda-watch.*` systemd templates under
  `skills/core/cda-dev/templates/systemd/` (ADR-002). Do not enable from `install.sh`.
  Stop the timer to free the machine; prefer a dedicated host. Set `ORCH_AGENT` in its
  env file: with no parent session it exits 2 (ADR-010).
- `cdamux run --mode headless` does **not** open PRs from issues (ADR-001).
- No GitHub Actions PR checks: `orch: allow-no-checks` in `AGENTS.md` (or
  `ORCH_ALLOW_NO_CHECKS=1`) makes empty checks green. Poll live worker state under
  `$CDAMUX_HOME/runs/`; `.orch/run/` keeps work artefacts only.
- ADR-016: `cdamux merge` (rebase merge under `.orch/merge.lock`, after fetch + rebase +
  re-verify when behind) is run by `cdamux run` after verify + review + checks
  green-or-allowed-none **only** when the GitHub PR files and the diff are the meta
  allowlist (`foam/board/**`, `foam/prd/`, `foam/plans/`, `foam/decisions/`, other foam
  except `foam/features/**`). Workers never merge themselves. Otherwise the maintainer
  merges, or names the PR and the cdamux orchestrator runs
  `cdamux merge --repo R N --allow-paths any` (amendment 2026-12-07): no merge worker, no
  unordered merge. Never force-push to main. Every merge needs a review verdict for the
  head (`cdamux run --mode review --pr N`), `--allow-paths any` included.
