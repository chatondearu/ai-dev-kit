# PLAN-686 — Linux bubblewrap renderer and spawn detection

- **Status**: ready
- **PRD**: [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 2]]
- **Card**: [[../board/686-boundary-bwrap-linux|686]] · **GitHub**: [#686](https://github.com/chatondearu/ai-dev-kit/issues/686)
- **Blocked by**: #685 (merged, PR #710)
- **Date**: 2026-12-19

## Summary

`BoundaryPlan` (`cdamux-core/src/boundary.rs`, #685) renders only a Seatbelt profile; `--guard=sandbox` is refused off macOS (`sandbox_refusal` in `worker.rs`). Add a bubblewrap renderer for the same plan and detect at spawn whether unprivileged user namespaces work.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | One plan for every client; Seatbelt on macOS, bubblewrap on Linux; no silent unsandboxed run |
| [[../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | "No relay, tailnet token" rules stay true; text guard stays the default until #688 |
| [[../decisions/ADR-017-worktree-build-cache-cleanup\|ADR-017]] | Build caches stay in the write set |

Owner decision (comment on #686, 2026-12-19): implement and unit-test on macOS, asserting the rendered bwrap argv; no live bwrap in tests. The PR body ends with the single command the owner runs on a Linux host (neo-nix) for the live check (about 5 min). Merge only after that check passes.

## Scope

### In scope

- `BoundaryPlan::bwrap()` (same read set, write set, network allowlist and broker socket as `seatbelt()`), pure function returning argv, so it compiles and is tested on macOS.
- Spawn detection (Linux only): a probe of unprivileged user namespaces (`bwrap --unshare-user --ro-bind / / true`, or `/proc/sys/kernel/unprivileged_userns_clone` and `user.max_user_namespaces`); no support → refusal naming the fix, no worker started.
- `sandbox_refusal` and `worker sandbox-run` take the Linux branch.
- `doc/configuration.md` and `cdamux/docs/client-parity.md`: `--guard=sandbox` on Linux.

### Out of scope

Seatbelt changes, native client flags (#687), default flip (#688), docs of ADR status (#689).

## Technical approach

- Argv shape: `--die-with-parent --unshare-all`, no `--share-net`: network only through the proxy and the broker, reached over bind-mounted Unix sockets. Check first how `worker_sandbox.rs` exposes the proxy (loopback port vs socket). If it is a loopback port, `--unshare-net` cannot reach it: record the replacement (for example a socket-forwarding shim) in this plan as a decision before coding, never a silent fallback to shared network.
- Read set: `--ro-bind` per readable root, `--tmpfs` for `/tmp`, `--proc /proc`, `--dev /dev`. Write set: `--bind` per `write_set()` entry. Secrets paths absent from the mount namespace, not denied.
- Environment is cleared by the supervisor as today (`env_allowed`); bwrap does not change that.
- Paths are rendered through a shell-free argv (`Vec<String>`), never a joined string.

## Tasks

- [ ] Test (red): golden argv per client (claude, codex, cursor, grok, opencode, antigravity), with and without `--web`; one assertion that no git host or non-allowlisted path is bound.
- [ ] `BoundaryPlan::bwrap()` renderer.
- [ ] Detection function (pure parser of probe output, tested with canned outputs for "ok", "EPERM", "binary missing"); wire into `sandbox_refusal` on Linux with an actionable message (sysctl or `kernel.apparmor_restrict_unprivileged_userns` hint).
- [ ] `sandbox-run` Linux branch executes `bwrap` with the rendered argv.
- [ ] Docs lines; PR body ends with the owner's Linux command (write outside the worktree fails, network outside the broker fails, `git log` and `grep` with backticks pass).

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Golden argv diverges from a real bwrap run | Owner's live check before merge; argv built from `write_set()` so it cannot drift from the Seatbelt plan |
| Ubuntu 24.04 AppArmor blocks user namespaces | Detection message names `kernel.apparmor_restrict_unprivileged_userns=0` |
| Proxy reachable only on loopback | Decide in the PR, record in the plan before coding the renderer |

## Test plan

- [ ] `cargo test -p cdamux-core --lib boundary` green on macOS (argv goldens, detection parser).
- [ ] Linux live check by the owner (not run by the worker): one command in the PR body.

## Verification

- [ ] `bash scripts/verify.sh`
