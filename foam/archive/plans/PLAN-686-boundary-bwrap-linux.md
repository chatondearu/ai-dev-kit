# PLAN-686 — Linux bubblewrap renderer and spawn detection

- **Status**: ready
- **PRD**: [[../../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 2]]
- **Card**: [[../../board/686-boundary-bwrap-linux|686]]
- **GitHub**: [#686](https://github.com/chatondearu/ai-dev-kit/issues/686)
- **Blocked by**: #685 (merged, PR #710)
- **Date**: 2026-12-19

## Summary

`BoundaryPlan` (`cdamux-core/src/boundary.rs`, #685) renders only a Seatbelt profile; `--guard=sandbox` is refused off macOS (`sandbox_refusal` in `worker.rs`). Add a bubblewrap renderer for the same plan and detect at spawn whether unprivileged user namespaces work.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | One plan for every client; Seatbelt on macOS, bubblewrap on Linux; no silent unsandboxed run |
| [[../../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | "No relay, tailnet token" rules stay true; text guard stays the default until #688 |
| [[../../decisions/ADR-017-worktree-build-cache-cleanup\|ADR-017]] | Build caches stay in the write set |

Owner decision (comment on #686, 2026-12-19): implement and unit-test on macOS, asserting the rendered bwrap argv; no live bwrap in tests. The PR body ends with the single command the owner runs on a Linux host (neo-nix) for the live check (about 5 min). Owner decision 2026-12-19 (later): that live check (#746 § Owner command checks) moves to the final QA at plan end ([[PLAN-674-effect-based-boundary|PLAN-674 § Final QA at plan end]]); it no longer gates the merge.

## Scope

### In scope

- `BoundaryPlan::bwrap()` (same read set, write set, network allowlist and broker socket as `seatbelt()`), pure function returning argv, so it compiles and is tested on macOS.
- Spawn detection (Linux only): run a real probe, `bwrap --unshare-user --ro-bind / / true`. Not the `/proc/sys/kernel/unprivileged_userns_clone` file: it reports `1` on Ubuntu 24.04 while AppArmor (`kernel.apparmor_restrict_unprivileged_userns`) still blocks the namespace. No support → refusal naming the fix, no worker started.
- `sandbox_refusal` and `worker sandbox-run` take the Linux branch.
- `doc/configuration.md` and `cdamux/docs/client-parity.md`: `--guard=sandbox` on Linux.

### Out of scope

Seatbelt changes, native client flags (#687), default flip (#688), docs of ADR status (#689).

## Technical approach

- Argv shape: `--die-with-parent --unshare-all`, no `--share-net`. Network goes only through the proxy and the broker.

### Decision: how the sandbox reaches the proxy (record before the golden-argv task)

Checked in `worker_sandbox.rs`: the proxy is a **TCP loopback port** (`HTTPS_PROXY=http://127.0.0.1:{port}`, line 281; the credential service is a loopback port too); only the broker is a Unix socket. Under `--unshare-all` the sandbox has its own empty loopback, so the proxy is unreachable. Options:

| Option | Verdict |
| ------ | ------- |
| `--share-net` plus loopback-only rules | Rejected: bwrap has no packet filter, so the worker would reach every host loopback service. The Seatbelt plan (and its test, "another local port" denied) allows only the proxy and service ports; this would break parity. |
| **Forwarder shim**: the supervisor listens on a Unix socket per allowed loopback port and relays to `127.0.0.1:{port}`; the socket dir is bind-mounted; inside the namespace a tiny forwarder (`cdamux worker sandbox-fwd`, started before the client) listens on `127.0.0.1:{port}` and relays to the socket | **Chosen.** Keeps `--unshare-net`, so the allowed ports are exactly the proxy and service ports, same as Seatbelt. `HTTPS_PROXY` and the credential origin stay unchanged for the client. Cost: one small relay (about 40 lines, std only) and a fixed list of forwarded ports taken from the plan. |

If the forwarder cannot start, `sandbox-run` fails closed (no worker), never falls back to a shared network. The golden argv therefore includes the socket dir bind and the forwarder wrapper (`bwrap … -- cdamux worker sandbox-fwd --port <p>=<sock> … -- <client argv>`).
- Read set: `--ro-bind` per readable root, `--tmpfs` for `/tmp`, `--proc /proc`, `--dev /dev`. Write set: `--bind` per `write_set()` entry. Secrets paths absent from the mount namespace, not denied.
- Environment is cleared by the supervisor as today (`env_allowed`); bwrap does not change that.
- Paths are rendered through a shell-free argv (`Vec<String>`), never a joined string.

## Tasks

- [ ] Decision above recorded (done in this plan); the forwarder (`sandbox-fwd`) with a loopback round-trip unit test (relay a byte stream through a Unix socket).
- [ ] Test (red): golden argv per client (claude, codex, cursor, grok, opencode, antigravity), with and without `--web`; one assertion that no git host or non-allowlisted path is bound.
- [ ] `BoundaryPlan::bwrap()` renderer.
- [ ] Detection function: runs the real `bwrap --unshare-user --ro-bind / / true` probe; a pure parser of its exit status and stderr, tested with canned outputs for "ok", "EPERM / AppArmor", "binary missing"; wire into `sandbox_refusal` on Linux with an actionable message (sysctl or `kernel.apparmor_restrict_unprivileged_userns` hint).
- [ ] `sandbox-run` Linux branch executes `bwrap` with the rendered argv.
- [ ] Docs lines; PR body ends with the owner's Linux command (write outside the worktree fails, network outside the broker fails, **an allowlisted domain through the proxy works** — for example `curl -sS -o /dev/null -w '%{http_code}' https://github.com` returns 2xx/3xx while a non-allowlisted host fails — `git log` and `grep` with backticks pass). The positive check proves the forwarder, not only that the network is closed.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Golden argv diverges from a real bwrap run | Owner's live check in the final QA at plan end (PLAN-674); argv built from `write_set()` so it cannot drift from the Seatbelt plan |
| Ubuntu 24.04 AppArmor blocks user namespaces | Detection message names `kernel.apparmor_restrict_unprivileged_userns=0` |
| Proxy reachable only on loopback | Decided above: Unix-socket relay plus in-sandbox forwarder; fail closed if it cannot start |
| Merge conflicts with #687 (both edit `worker.rs` and `client-parity.md`) | #686 merges first; #687 rebases on it |

## Test plan

- [ ] `cargo test -p cdamux-core --lib boundary` green on macOS (argv goldens, detection parser).
- [ ] Linux live check by the owner (not run by the worker): one command in the PR body; run in the final QA (PLAN-674).

## Verification

- [ ] `bash scripts/verify.sh`
