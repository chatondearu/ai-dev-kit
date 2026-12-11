# PLAN-531 — fix(kit): worktrees start without mise/direnv/Claude trust prompts

- **Status**: ready
- **PRD**: [[../prd/PRD-530-toolchain-policy-and-worktree-trust|PRD-530]]
- **GitHub**: [#531](https://github.com/chatondearu/ai-dev-kit/issues/531)
- **Date**: 2026-12-10
- **Blocked by**: #530 (policy text)

## Summary

A worktree inherits the trust of its source repo; nothing else gets trust. The
kit checks trust before it starts an agent and fails closed with the exact
config line to add. The opt-in `cda.aitools` module makes the owner's trust
durable (mise + direnv); Claude folder trust is copied from the source repo
entry only.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] amendment 2026-12-10 | Rule 6: trust only owner project roots and worktree roots under them; inherit, never mint. Rules 1–2: `mise.toml` → one outer `mise exec`, else nix |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | No new worker allowlist entries; preflight runs in orch.sh / cdamux, not in the worker |
| [[../foam/decisions/ADR-003-cda-aitools|ADR-003]] | Trust option is opt-in, off by default; never enabled by `install.sh` |
| AGENTS.md gotcha | Tests and workers never write the real `~/.claude.json` / user config |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- **Preflight** (shared rule, two callers):
  - `skills/core/cda-dev/scripts/lib/agents.sh` before the agent starts in a worktree
  - `cdamux/crates/cdamux-core/src/worker.rs` `spawn_worker` before the tmux session
  - Checks, each only when the source repo has the file: `mise.toml` trusted
    (`mise trust --show` or equivalent read-only check), `.envrc` allowed
    (`direnv status`), Claude folder trust for the worktree path
  - Fail: refuse with one line naming the file and the config to add; no dead pane
- **Claude folder trust**: if the source repo's `projects.<path>.hasTrustDialogAccepted`
  is true in the active Claude config (`CLAUDE_CONFIG_DIR` aware), cdamux sets it for
  the new worktree path; otherwise refuse. Never for a path outside the source repo's
  worktree roots. Atomic write (temp + rename), keep unknown keys.
- **`cda.aitools` option** (e.g. `cda.aitools.trust.enable`, in `aitools/nix/common.nix`
  + `maid-deploy.nix`): writes `~/.config/mise/conf.d/cda-trusted.toml`
  (`trusted_config_paths`) and direnv `direnv.toml` `whitelist.prefix` from
  `deploy.projectsRoot` plus an explicit `trust.extraRoots` list; worktree roots
  (`<root>/**/.orch/worktrees`, `$CDAMUX_HOME/worktrees`) included
- **Docs**: `doc/configuration.md` (option + manual equivalent), `cdamux/docs/restore.md`
  "Dead agent, live pane" pointer to the preflight

### Out of scope

- Restore `--resume` of a never-started id (#532)
- Node-free hooks (epic #533)
- Any trust write from `install.sh`

## Technical approach

One decision function per side (bash in `agents.sh`, Rust in `cdamux-core`), same
inputs (source repo, worktree path, config paths), same refusal text. Claude trust
copy lives only in Rust (`cdamux worker spawn`); orch.sh calls `cdamux` for it when
present, else refuses with the manual line. mise/direnv trust is never written by
the preflight, only by the Nix option or by the owner.

## Tasks

- [x] Rust: `trust::check(source, worktree, env)` → `Ok | Refuse(line)` with unit tests (temp HOME)
- [x] Rust: Claude trust inheritance (read source entry, write worktree entry atomically)
- [x] Call it from `spawn_worker` before any tmux work
- [x] Bash: same checks in `agents.sh` preflight; `test_trust.sh` cases (trusted / untrusted / no files)
- [x] Nix: `trust.enable` + `trust.extraRoots`; eval test that only the listed roots appear
- [x] Docs: `doc/configuration.md`, `cdamux/docs/restore.md`
- [ ] Maintainer: confirm the real `mise trust --show` / `direnv status` output matches the parsers (denied to the worker)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Trust widens beyond owner roots | Inherit-only rule; test a path outside roots is refused |
| Corrupting `~/.claude.json` (large, shared by live sessions) | Atomic rename, keep unknown keys, refuse on parse error |
| `mise`/`direnv` absent on host | Skip that check when the tool or the source file is absent |
| Preflight blocks an existing working setup | Only refuses when the source repo has the file and the worktree is not trusted |

## Test plan

- [x] Untrusted `mise.toml` worktree → refused with the config line; trusted → starts (fake `mise`)
- [x] Source repo trusted in Claude config → worktree entry written; not trusted → refused
- [x] Path outside roots → refused, nothing written
- [x] Nix eval: trust files list only `projectsRoot` + `extraRoots` (+ worktree roots)

## Verification

- [x] `cargo test --workspace` (cdamux) and `bash scripts/verify.sh`
