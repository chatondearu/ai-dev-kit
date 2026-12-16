---
title: "feat(cda-hook): Fluffmind mapped-folder guard (K3) and worker allowlist/sandbox (K5)"
status: in-review
priority: P1
updated: 2026-12-16
---

## Goal

Slice 2 of the Fluffmind kit work: guarded agents cannot write a repo's mapped
folder by hand, and workers can call the `fluffmind` CLI (and nothing of Fluffmind's
lifecycle or data dir). Slice 1 shipped skill `cda-fluffmind` (K1, K6) and the
K2 switch in `cda-foam` / `cda-kanban` / `cda-prd` / `cda-plan`.

Brief: [fluffmind `agents-kit-brief`](https://github.com/chatondearu/fluffmind/blob/main/foam/board/agents-kit-brief.md)
· fluffmind PRD-052 · fluffmind ADR-034 · kit
[[../decisions/ADR-019-worker-permission-boundary|ADR-019]].

## K3 — guard in `cda-hook` (brief text)

> In a repo with `.fluffmind.toml`, deny Edit / Write / apply_patch and shell writes
> (`>`, `tee`, `mv`, `rm`, `git add`) under `<folder>/`; reads stay allowed but the
> skill prefers the CLI. Message points at K1. This is a convenience for guarded
> agents, not the boundary: Cursor's hook is not one (kit ADR-019), and people and
> other CLIs are unguarded. The boundary is the repo's PR check (A9, `mapped-folder`).

## K5 — worker allowlist and sandbox, kit ADR-019 (brief text)

> Allow `fluffmind note …`, `fluffmind outbox list`, `fluffmind outbox retry`,
> `fluffmind agent status`; keep `outbox apply`, `agent login` and `agent login
> --desktop` out (`--kind ask`, the user decides; an exit 2 is asked too). The OS
> sandbox lets the binary **read** `<config dir>/fluffmind/credentials.toml` only,
> write the outbox folder (`<state dir>/fluffmind/outbox/`), and reach loopback / the
> configured origin. **The Fluffmind data dir stays denied to workers** (read and
> write): it holds `fluffmind.db` (sessions, agent tokens, remote device
> credentials in plain) and the GitHub deploy keys (`<data dir>/keys/<vault>/id_ed25519`).
> **Workers only call the CLI; Fluffmind's lifecycle is the user's** (owner D4).
> Deny `fluffmind serve`, `fluffmind mcp`, the bare `fluffmind` (desktop) and any
> launcher or service command (`open -a Fluffmind`, `launchctl`, `systemctl --user`,
> `schtasks`, `brew services`) to workers. The local agent service is turned on by
> the user in app-wide Settings → Agents (A5) and kept up by the OS; when it is off,
> the CLI exits 2 with that message, and the skill relays it to the user.

## Acceptance

- [x] K3: in a repo with `.fluffmind.toml`, Edit / Write / apply_patch and shell
      writes (`>`, `tee`, `mv`, `rm`, `git add`) under `<folder>/` denied, message
      names `cda-fluffmind`; reads allowed; no mapping file → unchanged (table tests in
      `cda-hook/tests/fluffmind.rs`)
- [x] K5: worker allowlist holds exactly `fluffmind note …`, `outbox list`,
      `outbox retry`, `agent status`; `outbox apply`, `agent login` (`--desktop`),
      `serve`, `mcp`, bare `fluffmind` and launcher / service commands refused (test each)
- [x] K5: sandbox profiles (Codex, Grok) read `credentials.toml` only, write the outbox
      folder only, deny the Fluffmind data dir read and write (test)
- [x] ADR-019 amendment recorded for the K5 allowlist and sandbox (2026-12-16)
- [ ] `bash scripts/verify.sh` green — red on this host only in `test_silent_graph.sh`
      (#463 watchdog timings, a file this PR does not touch); every other suite green
