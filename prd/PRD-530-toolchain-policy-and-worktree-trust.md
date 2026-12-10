# PRD-530 — toolchain policy and worktree trust

- **Status**: approved
- **GitHub**: [#530](https://github.com/chatondearu/ai-dev-kit/issues/530), [#531](https://github.com/chatondearu/ai-dev-kit/issues/531), [#532](https://github.com/chatondearu/ai-dev-kit/issues/532)
- **Date**: 2026-12-10
- **Tags**: #product #tooling #orchestration #cdamux

## Problem

On 2026-12-10 the global cdamux orchestrator could not start workers on an app
repo:

- `orch.sh` refused to start `claude` because `node` was not on its PATH (no
  mise or direnv in that shell). The node part is the node-free hooks epic.
- Worktrees under `<repo>/.orch/worktrees/` and `$CDAMUX_HOME/worktrees/` hit
  "mise.toml not trusted", the Claude folder-trust dialog and a blocked
  `.envrc`. The pane fell back to a shell and the worker never started.
- `cdamux restore` then tried `claude --resume <id>` on a conversation id that
  was pre-assigned but never started, and failed again.

The owner fixed trust by hand (mise `conf.d` trusted paths, per-repo
`hasTrustDialogAccepted`). Nothing in the kit says which toolchain manager a
repo uses, or what a worker does when a tool is missing.

## Goals

- [ ] One written policy: `mise.toml` → Mise; NixOS / dotfiles / micro-tool /
      script repo without it → Nix; app repo without it → propose one; missing
      tool → `ask` with the exact `mise.toml` line, never a silent install; kit
      deps from the kit Nix package
- [ ] A worktree of an owner project starts its agent with no trust prompt
- [ ] No trust is granted outside owner project roots
- [ ] Restore never resumes a conversation that never started

## Non-goals

- Rewriting hooks in Rust (node-free hooks epic)
- Writing `mise.toml` in other repos
- Login-restore scope (#479)
- Any change to the ADR-019 allowlist (no new install commands for workers)

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Global orchestrator | Spawns a worker on an app repo with `mise.toml`; the worktree is trusted because its source repo is, and the toolchain runs via `mise exec` |
| Worker missing `pnpm` | Sends `ask` with `pnpm = "9"` for `mise.toml`; adds it to its PR only after approval |
| Owner on a fresh host | Enables the `cda.aitools` trust option once; mise and direnv trust the owner roots and worktree roots, nothing else |
| Owner after a failed spawn | `cdamux restore` starts a fresh conversation instead of failing on `--resume` |

## Requirements

### Functional

- [ ] #530 — ADR-013 amendment 2026-12-10 (shipped with this PRD); rule, skill
      `nix-develop-shell` and worker preamble carry the same ladder and the
      missing-tool `ask`
- [ ] #531 — preflight in orch.sh and `cdamux worker spawn` refuses an
      untrusted worktree with one actionable line; opt-in `cda.aitools` option
      writes mise `trusted_config_paths` and direnv `whitelist.prefix` for owner
      roots and worktree roots only; Claude folder trust is inherited from a
      trusted source repo only
- [ ] #532 — restore / restart (without `--fresh`) resume only a started
      conversation; a never-started id gets a fresh launch with the stored
      prompt, launch flags and account

### Non-functional

- [ ] Fail closed: an untrusted worktree is refused, never trusted on the fly
- [ ] Tests never touch the real `~/.claude.json`, mise or direnv config (temp
      `HOME`, `XDG_CONFIG_HOME`, `CLAUDE_CONFIG_DIR`)
- [ ] `[aitools]` trust option off by default (ADR-003)
- [ ] English artifacts; Conventional Commits; `bash scripts/verify.sh`

## Children

| Issue | Scope | Lane | Blocked by |
| ----- | ----- | ---- | ---------- |
| [#530](https://github.com/chatondearu/ai-dev-kit/issues/530) | Policy text: rule, skill, worker preamble (ADR amendment already here) | fast (issue body is the brief) | — |
| [#531](https://github.com/chatondearu/ai-dev-kit/issues/531) | Worktree trust preflight + `cda.aitools` trust option | plan: [[../plans/PLAN-531-worktree-trust-preflight|PLAN-531]] | #530 |
| [#532](https://github.com/chatondearu/ai-dev-kit/issues/532) | Restore resumes only a started conversation | fast (issue body is the brief) | — |

#530 and #532 are the dispatch frontier. #531 waits for #530 so the preflight
messages quote the final rule text.

## Related project memory

- ADRs: [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] (amended), [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]], [[../foam/decisions/ADR-003-cda-aitools|ADR-003]], [[../foam/decisions/ADR-009-cdamux-session-restore-registry|ADR-009]]
- Prior: [[PRD-290-mise-alongside-nix|PRD-290]], #441 (Cursor `--trust`)
- Not duplicates: #479 (which sessions login restore revives)

## Open questions

None for #530–#532. Node-free hooks shape (binary name, non-Nix install,
opencode plugins) is pending with the owner in the separate epic.

## Success metrics

- A worker spawned on an owner app repo with `mise.toml` reaches its first
  prompt with no trust dialog
- An untrusted path outside owner roots is refused with the config line to add
- `cdamux restore` of a never-started worker starts it, no "conversation not
  found"

## Implementation pointer

Plan: `plans/PLAN-531-worktree-trust-preflight.md`. #530 and #532 run from their
issue briefs.
