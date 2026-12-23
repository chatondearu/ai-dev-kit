---
title: "fix(cdamux): sandboxed workers cannot use the project toolchain (nix, mise, node, java)"
status: backlog
priority: P1
updated: 2026-12-23
github_issue: 1036
---

**Maintainer decision needed (security)** before this card is `ready`.

## Goal

A worker under the default `--guard=sandbox` can run its project's verify command on a Nix or mise project, or is told at spawn what is missing.

## Evidence

Field report 2026-12-23 (cdamux 0.1.0, NixOS). Read from code on main at 6f03eada, **not reproduced in a live sandbox**. The owner check listed in PR #746 covers writes, network and reads, not a project toolchain.

| Symptom | What `worker_sandbox.rs` says |
| ------- | ----------------------------- |
| `nix develop` fails, `~/.cache/nix` read-only | `TOOLCHAIN_READ` lacks `.cache/nix`; no nix path is writable |
| `mise.toml` untrusted | `.local/state/mise` is read-only and `MISE_*` is not in `ENV_ALLOW`; cause not established |
| No `node` / `java` on PATH | PATH comes from the pane, so dev-shell tools are absent; `java` is not in `BUILD_TOOLS`, `JAVA_HOME` not in `ENV_ALLOW` |
| `git ls-remote` fails on ssh_config ownership | Network git is meant to fail (ADR-028): use `cdamux worker fetch`. The ownership error is probably the user namespace (inference) |

## Options (not chosen)

- **A. Resolve the dev environment outside.** The supervisor captures the project's dev shell or mise environment before the sandbox starts and passes PATH plus a closed variable list. No new write path. The capture runs project code (`flake.nix`, `mise.toml`) outside the sandbox: only for a project the owner trusts.
- **B. Private caches.** Give the worker its own nix cache dir inside its sandbox dir. The host cache stays untouched; cold start, and evaluation may need the network and the nix daemon socket.
- **C. Bind the host caches writable** (`~/.cache/nix`, mise state). Simplest and weakest: a worker can alter a cache or a trust record that later unsandboxed commands use.
- **D. Report only.** Spawn checks the verify command's tools and refuses with the fix named. No boundary change; such projects keep `--guard=text`, which stays for one release only.

## Acceptance

- [ ] The symptoms are reproduced in a live sandbox, or recorded as not reproducible.
- [ ] The maintainer's choice is recorded as an [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] amendment.
- [ ] A sandboxed worker runs the verify command of a Nix project and of a mise project, or spawn refuses and names the fix.
- [ ] The worker prompt names `cdamux worker fetch` for network git.
- [ ] `bash scripts/verify.sh` green.
