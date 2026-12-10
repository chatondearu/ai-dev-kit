# PLAN-534 — fix(cdamux): cda-hook crate and Rust worker guards; orch.sh no longer needs node

- **Status**: ready
- **PRD**: [[../prd/PRD-533-node-free-kit-hooks|PRD-533]]
- **GitHub**: [#534](https://github.com/chatondearu/ai-dev-kit/issues/534) (P0, epic #533)
- **Date**: 2026-12-10

## Summary

Create the `cda-hook` crate and port the worker guards to it. Both settings
templates call `<abs cda-hook> push-guard …` instead of `node <guard>.mjs`.
cdamux and orch.sh resolve `cda-hook`, not node. Guard behaviour is unchanged
and stays fail closed.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | Same allow/deny table; fail closed (`|| exit 2`); the two templates stay identical (`test_agents.sh`); a path with a quote, paren or `*` is refused |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] amendment rule 5 | Kit deps from the kit Nix package, never the project toolchain |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] / #460 | Guard install stays replaceable when a previous file is mode `0444` (now a binary path, no copy needed) |

Do not violate accepted ADRs without superseding them.

## Carried from card worker-writer-flow

`cda-hook push-guard` must carry the explicit own-branch push rule and the
`--unguarded` semantics from [[../foam/board/worker-writer-flow|worker-writer-flow]]
(ADR-019 amendment 2026-12-10):

- Allowed: only `git push [-u] [--force-with-lease…] origin HEAD:refs/heads/<own>`. The
  colon-less `origin <own>`, bare, other-branch and default-branch pushes stay refused,
  and the refusal prints the accepted form. `push.autoSetupRemote` must not block it.
- Credential helper: a URL-scoped `credential.<url>.helper` is accepted when empty or
  exactly `!<absolute path ending in /gh or /.gh-wrapped> auth git-credential` (no shell
  metacharacter in the path); any other value is refused. Read config with
  `git config -z` and match key and value separately.
- `--unguarded` (Claude, per-spawn flag only): the rendered settings have no `PreToolUse`
  hook and the worker runs `--permission-mode default`.
- Also port: the `git apply` rule (plain line, own repo, no `--unsafe-paths`, no glob) and
  the trailing `--allow=<prefix>` arguments (`worker_optin.rs` inserts them before
  ` || exit 2`).

Ported after #539 merged: `cdamux/crates/cda-hook/tests/guards.rs` and `test_agents.sh`
cover these rules against the binary.

## Scope

### In scope

- `cdamux/crates/cda-hook/` (binary `cda-hook`, deps: std + `serde_json` at most; no tmux/TUI crates), added to the workspace
- Subcommands: `push-guard <branch> <default> <worktree> <kit>` (port of `worker-push-guard.mjs`, 618 L), `codex-guard …` (`worker-codex-guard.mjs`), `agy-hook …` (`worker-agy-hook.mjs`); same stdin JSON, exit codes and stderr text
- Templates `cdamux/config/worker-settings.json` + `skills/core/cda-dev/templates/worker-settings.json`: `'__NODE__' '__GUARD__' …` → `'__CDA_HOOK__' push-guard …`
- `cdamux-core/src/worker.rs`: `node_bin()` → `cda_hook_bin()` (sibling of the running `cdamux` exe, then PATH; absolute path or refuse); update Claude settings, Cursor `guard.json`, Codex `guard_cmd`, sandbox guard argv, agy `hook_argv`; drop the `include_str!` of the `.mjs` guards
- `worker_sandbox.rs`: sandbox tool allowlist and readable dirs swap node for `cda-hook`; `opencode_plugin` emits a thin plugin that spawns `cda-hook push-guard` (Q3a)
- Cursor: `status.js` reads an argv from `guard.json` instead of `{node, guard}` (minimal JS change; the full port is #535)
- orch.sh `orch_agent_settings` / `orch_render_settings` (`agents.sh` ~L269-320): require `cda-hook` (absolute path: `CDA_HOOK` env, else PATH), stop copying `worker-push-guard.mjs` into `.orch/run/`; refuse with one line when absent
- Nix: `flake.nix` `packages.cda-hook`; `cdamux/nix/package.nix` installs `cda-hook` in `$out/bin`
- Delete `cdamux/config/worker-push-guard.mjs`, `worker-codex-guard.mjs`, `worker-agy-hook.mjs` and `skills/core/cda-dev/templates/worker-push-guard.mjs` once nothing references them
- Docs: ADR-019 amendment line (guard is `cda-hook push-guard`; "two copies of the guard" becomes one binary), `doc/configuration.md`, `cdamux/docs/client-parity.md`

### Out of scope

- cdamux session hooks (#535), kiss hooks (#536)
- Any change to what the guard allows

## Technical approach

Port test-first: lift the allow/deny cases from `test_agents.sh` (L251-359, L652)
and the `worker.rs` / `worker_sandbox.rs` guard tests into a table-driven Rust
test in `cda-hook`, run it against the JS guard once to confirm the table, then
implement until green. Keep the CLI argv identical to the JS one so the
template change is only the executable.

## Tasks

- [x] Workspace crate + `push-guard` with the table test (deny/allow, branch rules, kit scripts, quoting)
- [x] `codex-guard`, `agy-hook` ports + tests
- [x] Templates + both renderers (`worker_settings_json`, `orch_render_settings`); identity test kept
- [x] cdamux callers (`cda_hook_bin`), sandbox allowlist, opencode thin plugin, Cursor `guard.json` argv
- [x] orch.sh: no node, no guard copy; PATH-stub test with node absent
- [x] Nix outputs; delete the `.mjs` guards; ADR-019 amendment + docs

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Port drifts from the JS guard (security) | Table test run against JS first, then Rust; reviewer diffs the deny list |
| Binary not found at runtime → unguarded worker | `cda_hook_bin()` returns an error and spawn refuses; test |
| Running workers keep old settings pointing at deleted `.mjs` | Old `$CDAMUX_HOME/settings/*.mjs` left in place; new spawns use the binary |

## Test plan

- [ ] Table test: every former JS guard case, same verdict
- [ ] Rendered settings (cdamux + orch.sh) contain `cda-hook`, no `node`; templates identical
- [ ] orch.sh with node removed from PATH starts a guarded `claude` stub
- [ ] `cda-hook` missing → spawn refused, no worker started

## Verification

- [ ] `cargo test --workspace` (cdamux), `bash scripts/verify.sh`, `nix build .#cda-hook .#cdamux`
