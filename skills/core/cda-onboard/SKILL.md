---
name: cda-onboard
description: >-
  Audit and enable a project for the kit: report what is missing or stale (agents / foam,
  toolchain, cdamux roots, worker opt-in and grants, modules) with the exact fix, and record it in
  `.cda/onboard.json`. Use when the user says "cda-onboard", "onboard this project", "audit
  the project setup", asks why a worker was denied `pnpm build` or a similar project
  command, or after a kit / cdamux update.
---

# cda-onboard

Two modes:

| Mode | Does |
| ---- | ---- |
| `audit` (default) | Scan the project and host, one grouped report, propose the cdamux config change, write `.cda/onboard.json` |
| `enable <module>` | Not available yet (card `foam/board/onboard-enable`). Say so; do not improvise a recipe |

## audit

1. Run the script from this skill's directory, on the project:

   ```bash
   bash <skill dir>/scripts/audit.sh <project dir>
   ```

2. Give the user the report: `missing` first, then `stale`, `unsupported`; keep each fix.
3. If it shows a config diff, show it **as is** and ask. Only after an explicit yes:

   ```bash
   bash <skill dir>/scripts/audit.sh --apply <project dir>
   ```

4. Propose the other fixes (below); run one only when the user asks.
5. `.cda/onboard.json` is committed with the project (shared by clones and worktrees).

`--read-only` writes nothing at all (auditing a repository you must not touch).

## Optional worker grants

Sandboxed workers get neither of these unless the owner grants it, per project, in the
cdamux user config (works with or without NixOS). The audit reports each one as granted or
not and prints the exact lines:

```toml
[worker.projects."<main checkout>"]
github_read = true
fluffmind = { vault = "<vault id>", folder = "<folder>" }
```

| Key | Exposes to the project's sandboxed workers | Host prerequisite |
| --- | ------------------------------------------ | ----------------- |
| `github_read` | Read only: this repo's issues, PRs, comments, reviews and CI logs, with your gh login (no token enters the sandbox). Origin on github.com only | `gh auth login` |
| `fluffmind` | Read **and write** the notes under `folder` (`""`: whole vault) with your credentials; `move` rewrites links anywhere in the vault; optional `server` | `fluffmind` on PATH and logged in (`cda-fluffmind`) |

Both bring text written by others, which can try to steer the worker. Not for `--here`
workers. After a cdamux update run `cdamux restart --all`. A grant is read at each request,
so a worker already running can use a new one, but only workers spawned after it are told its
commands. An invalid `vault`, `folder` or `server` grants nothing: the audit reports it.
Details: `doc/configuration.md`.

Show the printed section **as is**. Never add a grant line yourself, `--apply` included:
the owner does it. A managed config (symlink into the Nix store or out of `$HOME`): the
change goes in their config system.

## cdamux config write rules

The script enforces these; never work around them by editing the file yourself.

| Case | Result |
| ---- | ------ |
| `CDAMUX_AGENT_ID` set (any cdamux agent session) | Proposals printed, config untouched (ADR-019: an agent never widens its own boundary). Do not unset the variable |
| Config is a link into `/nix/store` (nix-maid, home-manager), or a link leading out of `$HOME` | Nothing written; TOML patch and a prompt for the host-config agent |
| Otherwise | Diff shown; `--apply` appends. Existing lines and comments are never rewritten |
| Appending would not parse (the project's table already exists) | Block printed; the user merges it by hand |

Allow entries come from the project's tooling and each one passes `cdamux config check`, so
a bare runner (`pnpm`, `pnpm exec`, `npx`, `bash`) is never proposed. `cdamux run` workers
read `[worker.projects]` only under `ORCH_GUARD=text`.

`cdamux config check [--allow <entry>]… [--project <path>]` can be run on its own to
validate hand-written entries.

## Boundaries

| Concern | Owner | cda-onboard does |
| ------- | ----- | ---------------- |
| `AGENTS.md`, `foam/` (with `foam/prd/`, `foam/plans/`) | `cda-agents` (`setup-agents.sh`) | Reports missing / stale, prints the command; never writes them |
| Old layout: root `prd/`, `plans/` (ADR-025) | `cda-foam` (`migrate-layout.sh`) | Reports it with the exact migration command; never runs it |
| `mise.toml`, `flake.nix`, `.envrc` | `nix-direnv-setup`, `nix-develop-shell` (ADR-013) | Reports, proposes the line or the skill; never creates `mise.toml` without the owner's OK |
| Host PATH of kit tools | `scripts/doctor.sh` (ADR-001) | Runs it and includes its verdict; never installs |
| cdamux user config | `cdamux` (`config check`, `worker_optin.rs`) | Rules above |
| Optional modules | Each module's skill | Reports; `enable` comes later |

Per-agent files and unsupported clients: [clients.md](clients.md).
