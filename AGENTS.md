# Agent guide

<!-- agents-setup:managed -->

## Mandatory workflow

Every feature, fix, or decision that affects product, architecture, or design
must follow this sequence:

1. Follow the foam protocol (`cda-foam` § Protocol): read this file and
   `foam/index.md`, search ADRs/PRDs/plans and GitHub issues/PRs, confront the
   proposal with recorded decisions, cite sources.
2. Any feature or fix requested in chat — one subject or several — goes through
   `cda-dev` intake (`cda-dev/prompts/intake.md`): one round of questions, a
   breakdown, GO. A single child issue is fine. Do not start coding from chat,
   except a trivial fix (typo, one file and about 20 lines, no product decision):
   branch → commit → PR. Lane routing source:
   `cdamux/crates/cda-hook/src/kiss.rs` (`ROUTING` / `ORCH_ROUTING`).
3. For non-trivial scope, before coding a Kanban issue, `foam/prd/PRD-<n>-*.md` and
   `foam/plans/PLAN-<n>-*.md` exist (create the missing ones). A fast-lane Ready
   issue may use its triage agent brief instead (`cda-dev`, `cda-triage`).
4. After shipping or deciding: update foam (ADR, PRD status, feature lists) and
   refresh this file when stack or skills change.

Skills: **cda-foam**, **cda-prd**, **cda-plan**,
**cda-dev**, **cda-graph**, **cda-kanban**, **cda-doc-hygiene**,
**cda-agents**, **cda-commit**, **cda-review**.

## Project memory (foam)

| Path | Purpose |
| ---- | ------- |
| `foam/index.md` | Map of Content — start here |
| `foam/decisions/` | Architecture Decision Records |
| `foam/prd/` | Product requirements |
| `foam/plans/` | Implementation checklists |
| `foam/board/` | Kanban execution status (ADR-016) |

Sync feature lists: `cda-foam/scripts/import-kanban.sh`.

Cursor rule (if present): `.cursor/rules/product-memory.mdc`.

## Skills by context

| When | Skill |
| ---- | ----- |
| Bootstrap / update this file | `cda-agents` |
| Audit a project's setup (roots, worker opt-in, gaps) | `cda-onboard` |
| ADRs, foam graph, import kanban | `cda-foam` |
| PRD from Kanban issue | `cda-prd` |
| Implementation plan from PRD | `cda-plan` |
| Feature / fix request in chat (one or many) → intake, PRs | `cda-dev` |
| Interactive cdamux orchestrator session | `cda-orchestrator` |
| Graph orchestration (parallel workers, graph-plan) | `cda-graph` |
| Issues, board, PRs, milestones | `cda-kanban` |
| Foam / PRD / plan layout verify | `cda-doc-hygiene` |
| Commits | `cda-commit` |
| Code review | `cda-review` |
| UI design: bold, anti-slop, brand DESIGN.md, a11y/UX audit | `cda-design` |
| Visual design pass (screenshot loop) | `cda-design-loop` |
| User-facing `doc/` | `cda-docs` |
| Library docs | `cda-context7` |
| Open a URL in Zen | `cda-browser` |
| Nix / direnv projects | `nix-develop-shell`, `nix-direnv-setup` |


## Stack — Infrastructure / Nix

- **Default: no `nix develop`.** Host / activated Mise / direnv PATH first;
  `nix develop -c` only after real `command not found` / wrong version, and at
  most **once per batch** (**nix-develop-shell**,
  [[foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]]). Never wrap
  `git`/`gh`/OS tools because a `flake.nix` exists. Never open a fresh develop
  for every `cargo`/`node`/`verify` call — that saturates disk under parallel
  agents. Optional Mise may pin Node/Rust; keep the flake for packages,
  modules, and hermetic `devShell` fallback. Prefer `mise activate` / one
  `mise run` — not shims.
- New projects: **nix-direnv-setup** for flake + direnv scaffold.
- Deployment / hosting decisions → ADR in `foam/decisions/`.

<!-- /agents-setup:managed -->

## Project-specific notes

_Add stack versions, deployment URLs, gotchas, and links below._

This repo **is** the ai-dev-kit: skills under `skills/<category>/<name>/`, linked into
agents by `install.sh`. Index: `skills/README.md`. Ideology: `PHILOSOPHY.md`.
Operator docs: `doc/README.md` (orchestration, architecture, configuration).
External tools list: `docs/recommended.md` only — do not create `docs/superpowers/`
or PRDs/plans outside `foam/prd/` / `foam/plans/` (see `foam/product/documentation-layout.md`).
Closed issue plans: `foam/archive/plans/`. This kit has not migrated yet (ADR-025
follow-up): existing PRDs and plans are still in the root `prd/` / `plans/`, which
tooling reads as a fallback.

**cdamux** (Rust agent/tmux orchestrator, ADR-004): in-tree at `cdamux/` until v0;
see `cdamux/AGENTS.md` and `cdamux/docs/research.md`. Nix package: `nix build .#cdamux`
(opt-in `cda.aitools.cdamux.*`, see `aitools/README.md`). Interactive session:
`cdamux orch new` + skill `cda-orchestrator` (not `orch.sh`). One orchestrator for all
projects: `cdamux orch new --global`, dispatch with `cdamux worker spawn --repo <path|project>`,
nest a project orchestrator with `orch new --child --path …`; live workers capped by
`[orchestrator].max_workers` (ADR-015). Token workflow (2026-12-07): `worker spawn --tier
small|medium|large|xxl` (ADR-010, ADR-024), `worker reap` for finished workers (ADR-011), a new
conversation for the same orchestrator with `cdamux restart <session> --fresh` — never
kill + `orch new --global` (ADR-009); `done` wakes are coalesced and `report` never wakes
alone (ADR-018).

Experimental opt-in companion: `aitools/` (`cda.aitools` Nix modules, ADR-003).
Never enabled by `install.sh`. Relocatable root: `CDA_AITOOLS_HOME`.

**Ops tooling: CLI first.** Prefer official CLIs (e.g. `coolify` via
`nix build .#coolify-cli` / `cda.aitools.coolify`) over inventing or wiring MCP
servers for the same job. Plugin: `cursor/plugins/local/coolify-ops/`.

**Verify (run before every PR):** host / activated Mise PATH first (`mise.toml` +
`.envrc` `mise env`). Prefer `mise activate` or direnv so tools are real
binaries — **not** Mise shims. One outer `mise run verify` / `mise exec` when
pins are needed. Do **not** wrap kit or `cdamux/` cargo/node commands in
`nix develop -c`. Last resort only if toolchain still missing after Mise.

```bash
# once per machine: mise trust && mise install
bash scripts/verify.sh
# or: mise run verify
# last resort only:
# nix develop -c bash scripts/verify.sh
```

**Gotchas**

- **Disk / I/O:** do not wrap routine agent commands in `nix develop -c`. See
  Stack — Infrastructure / Nix and skill **nix-develop-shell**.
- Never run `install.sh` against the real user config from a test or a worker:
  override `HOME`, `CLAUDE_CONFIG_DIR`, `CURSOR_HOME`, `XDG_CONFIG_HOME` with temp dirs.
- The live Claude config on the maintainer's machine is `CLAUDE_CONFIG_DIR=/cda/.claude`.
- The kiss hooks run on every session: keep them local-only, fail-open, fast.
- cdamux session hierarchy (ADR-007): `install.sh --cdamux-hooks` (or Nix
  `cda.aitools.cdamux.hooks.enable`) is opt-in and plain `install.sh` never wires it; tests of `ORCH_TMUX=1` use a throwaway tmux server
  (`TMUX_TMPDIR` temp dir + `-L <name>`), never the live one.
- AFK Ready pickup: `orch-auto.sh` + optional systemd templates under
  `skills/core/cda-dev/templates/systemd/` (ADR-002). Do not enable from
  `install.sh`. Stop the timer to free the machine; prefer a dedicated host.
  Set `ORCH_AGENT` in its env file: with no parent session it exits 2 (ADR-010).
- `headless.sh` does **not** open PRs from issues (ADR-001); use orch / orch-auto.
- This repo has **no** GitHub Actions PR checks. Orch treats empty checks as green when:
  orch: allow-no-checks
  (or `ORCH_ALLOW_NO_CHECKS=1`). Poll live worker state under `$CDAMUX_HOME/runs/`
  (and agents); `.orch/run/` keeps work artefacts only.
- ADR-016: `orch.sh` `gh pr merge --rebase --match-head-commit` (under
  `.orch/merge.lock`, after fetch + rebase + re-verify when behind) after verify +
  independent review + checks green-or-none **only** when the GitHub PR files
  and the worktree diff are the meta allowlist (`foam/board/**`, `prd/`,
  `plans/`, `foam/decisions/`, other foam except `foam/features/**`).
  Workers never merge themselves. Otherwise the maintainer merges, or names
  the PR and the cdamux orchestrator runs `merge-lock.sh --repo R merge N`
  (amendment 2026-12-07): no merge worker, no unordered merge. Never
  force-push to main.

verify: bash scripts/verify.sh (or mise run verify; nix develop only if toolchain missing)
