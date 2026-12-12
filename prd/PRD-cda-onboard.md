# PRD — `cda-onboard`: audit and enable a project for the kit

- **Status**: draft (maintainer decisions 2026-12-12: intake round and review of PR #592)
- **GitHub**: none (foam-only cards, ADR-016)
- **Date**: 2026-12-12
- **Tags**: #product #kit #cdamux #onboarding

## Problem

Bringing a project up to the kit's level is a manual checklist the maintainer keeps in
their head: `AGENTS.md` + foam (`cda-agents`), toolchain (`mise.toml` / flake / direnv,
ADR-013), cdamux discovery (`[[projects.roots]]`), the per-project worker opt-in
(`[worker.projects."<path>"] allow`, ADR-019 amendment 2026-12-10), and optional modules
(graphify, Playwright for `cda-design-loop`, `cda-prototype`, `cda-floorplan`,
`cda-context7`). Gaps show up as worker denials: on 2026-12-12 cdamux worker
`c-pw-check4` on fluffmind had to hand `! pnpm build` to the human. And nothing tells a
project its setup is stale after the kit or cdamux moves on.

## Decisions (maintainer, intake 2026-12-12)

- **Q1a — one portable skill** `cda-onboard`, two modes: `audit` and `enable <module>`.
  Not Claude's `/doctor`. Markdown + bash, portable across the agents `install.sh` links
  (Claude, Cursor, opencode, codex, antigravity). Per-agent bits (Claude `settings.json`,
  Cursor rules, MCP config files) come from a per-client table, like
  `cdamux/docs/client-parity.md`; an unsupported client is reported, never guessed.
- **Q2a (refined) — the skill is generic** and edits the cdamux user config only when it
  is not Nix-managed:
  - Config path: `$CDAMUX_CONFIG`, else `$XDG_CONFIG_HOME/cdamux/config.toml`, else
    `~/.config/cdamux/config.toml` (same order as `cdamux-core` `lib.rs`).
  - **Not Nix-managed** → it writes `[[projects.roots]]` and
    `[worker.projects."<path>"] allow = [...]` directly, after showing the diff.
  - **Nix-managed** (the file or a parent resolves into `/nix/store`, or a nix-maid /
    home-manager marker) → it prints the exact content to change and a ready-to-paste
    prompt for an agent working on the host config (e.g. `/etc/nixos`).
  - **Run by a cdamux worker** (`CDAMUX_AGENT_ID` set) → it never writes permissions,
    whatever the config is: propose only (ADR-019 point 1: an agent never widens its own
    boundary).
  - Allow entries respect `worker_optin.rs` `validate_entry`: no bare `pnpm` /
    `pnpm exec` / `npx` / `bash` …, precise prefixes only.
  - `orch.sh` workers do not honour `[worker.projects]` yet: card
    [[../foam/board/worker-readonly-allowlist|worker-readonly-allowlist]]. The audit says so
    when it proposes entries.
- **Q3a — state file** `.cda/onboard.json` in the project (kit rev, cdamux version, modules
  enabled, date). The session-start hook (`cda-hook kiss`) prints one line when the
  installed kit or cdamux is newer: rerun `cda-onboard audit`.
- **Q6a — trial project**: fluffmind.

## Decisions (maintainer, review of PR #592, 2026-12-12)

- **Nix-managed host**: the audit prints a patch (the exact content to change) and a
  ready-to-paste prompt for the host-config agent. No new `cda.aitools` option in this
  scope.
- **Validation from cdamux**: a `cdamux config check` subcommand runs `validate_entry`
  (and the config load) on proposed entries; no bash copy of the rules.
- **`.cda/onboard.json` is committed** (shared by clones and worktrees).
- **No state file**: session start prints one line suggesting `cda-onboard audit`.
- **Kit rev**: the Nix store path of the installed kit; "differs" is enough (no ordering).
- **Location**: `skills/core/cda-onboard/`.

## Goals

- [ ] One command tells a maintainer, for the current project, what is missing or stale
      and the exact fix for each item.
- [ ] Worker opt-in entries come from the project's real tooling, never a bare runner.
- [ ] Optional modules are switched on by one idempotent, reversible recipe each.
- [ ] A project learns its onboarding is stale at session start, in one line.

## Non-goals

- Installing host apps or graphify (ADR-001: the kit links config, never installs host
  tools; graphify belongs to the host / `cda.aitools`, ADR-008).
- Re-implementing `cda-agents` (AGENTS.md / foam bootstrap), `nix-direnv-setup` or
  `scripts/doctor.sh`: the audit calls or points at them.
- Editing a Nix-managed config or a host NixOS / nix-darwin config.
- Making `orch.sh` workers honour `[worker.projects]` (card `worker-readonly-allowlist`).
- A `cda.aitools` option for extra roots or `[worker.projects]` (Nix hosts get a patch and
  a prompt).
- Claude's built-in `/doctor`.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Maintainer, interactive session | Opens fluffmind, runs `cda-onboard audit`, reviews the diff for `config.toml`, accepts; the next worker runs `pnpm build` unattended |
| Maintainer on a Nix-managed host | Same audit; gets the TOML block and a prompt to paste into the agent that edits `/etc/nixos` |
| cdamux worker | Runs the audit as part of a spec; gets a report with proposals, writes nothing outside `.cda/onboard.json` |
| Any agent at session start | Sees "kit updated since last onboarding: run `cda-onboard audit`" once |

## Requirements

### Functional

**Boundary with existing skills**

| Concern | Owner | `cda-onboard` does |
| ------- | ----- | ------------------ |
| `AGENTS.md`, `foam/`, `prd/`, `plans/` | `cda-agents` (`setup-agents.sh`) | reports missing / stale; prints the `setup-agents.sh` command; never writes them |
| Toolchain (`mise.toml`, `flake.nix`, `.envrc`) | `nix-direnv-setup`, `nix-develop-shell` (ADR-013) | reports what the repo uses; proposes the `mise.toml` line or the skill to run; never creates `mise.toml` without the owner's OK |
| Host PATH of kit tools | `scripts/doctor.sh` (ADR-001) | runs it when found and includes its verdict |
| cdamux user config | `cdamux` (`worker_optin.rs`, `lib.rs` config path) | Q2a above |
| Optional modules | each module's skill | `enable <module>` recipe (card `onboard-enable`) |

**`audit`** (card [[../foam/board/onboard-audit|onboard-audit]])

- [ ] Read-only scan, then one report grouped by area (kit, agents/foam, toolchain,
      cdamux, modules), each item `ok | missing | stale | unsupported` with its fix.
- [ ] cdamux: the project's main checkout is under a `[[projects.roots]]` entry, else
      propose one; `[worker.projects."<main checkout>"] allow` entries proposed from the
      repo's tooling (package manager scripts and binaries, e.g. Playwright), each accepted
      by `cdamux config check` (new subcommand running `validate_entry`).
- [ ] Config write path per Q2a (diff first; append only, existing text and comments
      kept; never when `CDAMUX_AGENT_ID` is set).
- [ ] Writes `.cda/onboard.json` (committed): `{ "schema": 1, "kit_rev",
      "cdamux_version", "modules": [], "audited_at": "YYYY-MM-DD" }`; `kit_rev` is the Nix
      store path of the installed kit.
- [ ] Per-client table: which agent files the skill reads or writes for Claude, Cursor,
      opencode, codex, antigravity; a client without a row is reported `unsupported`.

**`enable <module>`** (card [[../foam/board/onboard-enable|onboard-enable]])

- [ ] One recipe file per module: graphify (wire / opt in only, ADR-001 / ADR-008),
      Playwright + `cda-design-loop`, `cda-prototype`, `cda-floorplan`, `cda-context7`.
- [ ] Each recipe states what it changes, how to undo it, and is idempotent (a second run
      changes nothing); it updates `modules` in `.cda/onboard.json`.

**Rerun signal** (card [[../foam/board/onboard-rerun-signal|onboard-rerun-signal]])

- [ ] At session start, when `.cda/onboard.json` exists and its `kit_rev` or
      `cdamux_version` differs from the installed ones, `cda-hook kiss` adds one line:
      `cda-onboard: kit or cdamux changed since <date>; run cda-onboard audit`.
- [ ] In a git repo with no `.cda/onboard.json`, one line instead:
      `cda-onboard: project not onboarded; run cda-onboard audit`.

### Non-functional

- [ ] Markdown + bash only (no node, no new dependency); runs on Linux and macOS.
- [ ] The audit never writes outside the project's `.cda/` and, on Q2a terms only, the
      cdamux user config.
- [ ] The session-start line costs no subprocess and fails open (kiss hook rules:
      local-only, fail-open, fast).

## Acceptance on the trial project (fluffmind)

On fluffmind (main checkout `/hdd/dev/chatondearu/fluffmind`), `cda-onboard audit` proposes
at least:

```toml
[worker.projects."/hdd/dev/chatondearu/fluffmind"]
allow = ["pnpm install", "pnpm build", "pnpm run test:parity", "pnpm exec playwright"]
```

Evidence: cdamux worker `c-pw-check4` had to hand `! pnpm build` to the human
(2026-12-12). All four entries pass `validate_entry` today.

## Related project memory

- ADRs: [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]],
  [[../foam/decisions/ADR-003-cda-aitools|ADR-003]],
  [[../foam/decisions/ADR-008-graphify-code-graph|ADR-008]],
  [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]],
  [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (point 1, amendment
  2026-12-10 "Project opt-in")
- Cards: [[../foam/board/worker-readonly-allowlist|worker-readonly-allowlist]] (orch.sh
  opt-in), [[../foam/board/cdamux-config-preserve-comments|cdamux-config-preserve-comments]]
- Code: `cdamux/crates/cdamux-core/src/worker_optin.rs`, `lib.rs` (config path),
  `cdamux/crates/cda-hook/src/kiss.rs`, `aitools/nix/maid-deploy.nix` (config from a static
  template), `cdamux/docs/client-parity.md`

## Open questions

1. **Duplicate rules.** `pnpm install` and `pnpm build` are already in the worker template
   allowlist (ADR-019 point 3). Why `c-pw-check4` was denied `pnpm build` is not known
   (another form? a subdirectory? the guard?). Should the audit still propose entries the
   template covers, or should the denied line be investigated first?

Questions 2–7 of the first draft are decided (section above).

## Success metrics

- fluffmind workers run `pnpm build` and Playwright without an `ask` after one audit.
- A second `audit` / `enable` run on the same project changes nothing.
- No onboarding write ever happens from a worker session (test).

## Implementation pointer

[[../plans/PLAN-onboard-audit|PLAN-onboard-audit]],
[[../plans/PLAN-onboard-enable|PLAN-onboard-enable]],
[[../plans/PLAN-onboard-rerun-signal|PLAN-onboard-rerun-signal]]
