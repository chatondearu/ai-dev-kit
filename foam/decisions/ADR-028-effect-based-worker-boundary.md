# ADR-028 — Effect-based, client-agnostic worker boundary

- **Status**: accepted (amended 2026-12-31: text guard frozen until removal; a detected secret blocks, see the last amendments)
- **Date**: 2026-12-18
- **Tags**: #security #cdamux #autonomy
- **Supersedes**: [[ADR-019-worker-permission-boundary|ADR-019]] (text guard, `--unguarded`)
- **Amends**: [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] (no CLI refused for lack of a guard), [[ADR-017-worktree-build-cache-cleanup|ADR-017]] (the sandbox write set includes build caches)

## Context

The text guard judges command spelling. Audit §2.1: 1 186 denials in 269 worker sessions, 23 % of them pure reads, and 79 % of worker asks exist because a command was refused. ADR-019 itself says the guard "is not a sandbox". Only Claude runs guarded; Codex and Grok have a sandbox; Cursor, opencode and Antigravity need `--unguarded`. The real protections (branch ruleset, push helpers) are already client-independent.

## Decision

Owner decisions of 2026-12-18:

1. **One cdamux sandbox for every client** (Seatbelt on macOS, bubblewrap on Linux, plus proxy and broker, from `worker_sandbox.rs`). Write set = the worktree + build caches; network = allowlist through the proxy.
2. **Client sandboxes run inside it.** When a client has a native sandbox (Claude `sandbox.enabled`, Codex `--sandbox`, Factory, Gemini), it is enabled and stacked inside the cdamux sandbox: one write set and one network policy for all.
3. **`gh` and the user's token stay outside the sandbox.** `cdamux worker push|fetch|pr-create` is the only network git. GitHub rulesets on `main` (PR required, no force) and `worker/*` (creator-only push) are the backstop.
4. **The text guard is off by default.** `--guard=text` remains for one release; `codex_guard.rs`, the `agy_hook.rs` guard logic and `--unguarded` are deleted. About 15 deny patterns remain for clients that take deny rules.
5. **Deny decisions are `tool.call` events** with `decision` and `rule` (ids only, no bodies), journaled through [[ADR-027-event-log-source-of-truth|ADR-027]].
6. Risk tiers T0 / T1 / T2 select the sandbox plan (audit §5.2); the reviewer rule (independent review above 50 changed lines or on risk paths) is implemented by `cdamux run`, not here.

## Rules of ADR-019 that stay true

ADR-019 is superseded for the text guard and `--unguarded` only. These rules keep holding and are not reopened here:

- **Escalation, never relay**: a denied command or a permission prompt goes to the maintainer; the orchestrator never relays an approval and never runs the command itself.
- **No tailnet API without a token**: `CDAMUX_TAILNET_TOKEN`, else the minted `<config dir>/tailnet-token`.

## Amendment 2026-12-23: Claude subscription token (#1019)

A sandboxed Claude worker has an empty config dir, so the maintainer's login does not reach it. Maintainer decision: a `claude setup-token` token in `$CDAMUX_HOME/keys/claude-oauth` (refused unless private to its owner) is passed as `CLAUDE_CODE_OAUTH_TOKEN` to Claude workers only, and it wins over `keys/claude`. **Accepted risk:** the sandboxed worker can read this one-year token; the network allowlist limits where it can send it, `--web` does not. It is never written to argv, `spec.json`, events or records. The supervisor also pre-seeds the first-run state in the worker's `.claude.json`.

## Amendment 2026-12-23: Nix cache of the worker (#1036)

Maintainer decision (option A): a sandboxed worker of a Nix project gets a writable, disposable Nix cache of its own (`NIX_CACHE_HOME` under `$CDAMUX_HOME/sandbox/<host>/`); the maintainer's `~/.cache/nix` stays unwritable. It starts empty, is capped (`[worker] nix_cache_max_mib`, default 2 GiB) and is removed on kill, reap and `worker clean`. One per worker, never shared, so no worker reads what another wrote.

cdamux never changes a permission in the cache, alive or dead: a `chmod` follows a link the worker can swap in. An unlistable directory counts as over the cap; a directory a worker locked stays on disk, is reported, and its host name is not reused. The supervisor holds a lock beside the cache (where the worker cannot write) for the life of the run, so `worker clean` spares a live worker even after its session is renamed. **Accepted risk:** a hostile worker can leave data on disk, past the cap, until someone deletes it by hand.

Exception, decided the same day: `[worker.projects."<main checkout>"] default_nix_cache = true` in the host config (never a repo file; off by default) hands that project's workers `~/.cache/nix`, meant for the NixOS config project. **Accepted risk:** the maintainer's own `nix` trusts that cache.

Dev shell, decided the same day: only for projects with `dev_shell = true` in the host config, `nix print-dev-env --json` runs on the host at spawn, before the worker exists, and never at restore. It evaluates a copy of `origin/<default>` fetched from the remote into a repository no worker can write (the shared git objects are worker-writable, so the worktree is not trusted). The shellHook is not run; only `PATH` and a fixed list of `*_HOME` entries under `/nix/store` are kept. **Accepted risk:** the flake of the default branch is evaluated and built outside the sandbox. `mise env` never runs on the host; the worktree's mise config is trusted inside the sandbox only.

## Amendment 2026-12-30: GitHub reads through the broker

Maintainer decision (option A): decision 3 gains a read path. `[worker.projects."<main checkout>"] github_read = true` in the host config (never a repo file; off by default) lets that project's sandboxed workers run `cdamux worker gh-read`: issue list / view, PR view (with comments and reviews), PR checks, run view (with failing logs). The broker runs `gh` outside the sandbox; cdamux builds every argument and pins `--repo` to the GitHub origin of the worker's recorded repo. No `gh api`, no other repo, no write; output is capped. `gh` and the token still stay outside. The preamble names the command only to a granted worker. **Accepted risk:** text written by others (issues, comments, CI logs) reaches the worker as untrusted data, and so does whatever the maintainer's login can read in that one repo.

## Amendment 2026-12-30: project notes (Fluffmind) through the broker

Maintainer decision. **No sandbox reads Fluffmind's files any more**, granted or not: the config dir (`credentials.toml` holds the token of every vault), the outbox (what is queued there is later sent with those tokens) and the data dir are denied, and the local service's loopback port is no longer opened. This replaces the sandboxed part of ADR-019 amendment 2026-12-16 (K5). `[worker.projects."<main checkout>"] fluffmind = { vault = "…", folder = "…" }` in the host config (never a repo file; off by default; optional `server`) lets that project's sandboxed workers run `cdamux worker note read|search|query|history|write|create|patch|move`. The broker runs `fluffmind` outside the sandbox from a directory that is no repo; cdamux builds every argument, takes vault, server and folder from the grant only (the worktree's `.fluffmind.toml` chooses nothing), keeps note ids under the folder and filters `search` / `query` answers to it. Note text is at most 256 KiB in and 1 MiB out (refused, never cut). `restore`, `outbox`, `--vault`, `--server` and `--stdin` are refused. **Accepted risks:** text written by others reaches the worker as untrusted data; `move` rewrites links to the moved note anywhere in the vault; `create --template` renders any template of the vault's templates folder. **Not covered:** `--guard=text` workers have no OS sandbox and still run `fluffmind` with the user's credentials.

## Amendment 2026-12-31: the text guard until its removal (D3)

Maintainer decision D3 of the [[../plans/PLAN-factory-throughput|factory plan]]. Until `--guard=text` is removed, the text guard **only loses false refusals of reads and messages**, and a refusal shows the accepted form. **No new write form** is added to it. Slice 1.14 ([[../board/worker-readonly-allowlist|card]]) does this.

## Amendment 2026-12-31: a detected secret blocks (D6)

Maintainer decision D6 of the same [[../plans/PLAN-factory-throughput|plan]]. A detected secret (private key, token of a known form) **blocks publication and merge**: the broker refuses to publish it, and `cdamux merge` ([[ADR-032-cdamux-merge-locks-queue|ADR-032]]) repeats the check for the other routes. **Only the maintainer waives**, by fingerprint, in the host config; a repo file never adds a waiver. Refusals and events name the file and line, never the value. The list of forms is a net, not a guarantee: the rule "no secret in a worktree" stays. Slice 1.3 implements it ([`cdamux/docs/secrets.md`](../../cdamux/docs/secrets.md)): the broker also checks PR titles, PR bodies and project notes. A route that skips the broker (`--guard=text` workers publish with plain git) is checked only at merge, so after publication.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Trust each client's native sandbox alone | Different write sets and network policy per client; Cursor, opencode, Antigravity have none |
| `gh` and token inside the sandbox | Widens the blast radius; the broker already covers push, fetch and PR creation |
| Keep improving the text guard | Every false positive became a new closed grammar (root cause 1) |

## Consequences

- **Positive**: reads and worktree-local commands pass; every client has the same boundary; about 1 500 lines of guard code and 704 fixtures go away.
- **Negative**: a sandbox misconfiguration blocks all clients at once; Linux bubblewrap needs unprivileged user namespaces.
- **Constraint**: `ORCH_*` and worker prompts must not tell workers to write outside the worktree.

## References

- Issue [#674](https://github.com/chatondearu/ai-dev-kit/issues/674), plan [[../plans/PLAN-674-effect-based-boundary|PLAN-674]]; related #667, #615
- `cdamux/crates/cdamux-core/src/worker_sandbox.rs`, `cdamux/crates/cda-hook/src/push_guard.rs`
