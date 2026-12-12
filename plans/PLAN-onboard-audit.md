# PLAN — `cda-onboard audit`

- **Status**: draft
- **PRD**: [[../prd/PRD-cda-onboard|PRD cda-onboard]]
- **Card**: [[../foam/board/onboard-audit|onboard-audit]]
- **Date**: 2026-12-12

## Summary

New portable skill `cda-onboard` with the `audit` mode: a read-only scan of the project and
host, one grouped report with a fix per item, the cdamux config write path of decision Q2a,
and `.cda/onboard.json`. `enable` and the session-start signal are separate cards.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | Never install a host tool; `scripts/doctor.sh` checks, never installs |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | Toolchain proposals follow `nix-develop-shell`; no `mise.toml` without the owner's OK |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] point 1 | A worker never widens its own boundary: no permission write when `CDAMUX_AGENT_ID` is set |
| ADR-019 amendment 2026-12-10 | `[worker.projects]` lives in the user config only, keyed by the main checkout; entries pass `validate_entry` |
| [[../foam/decisions/ADR-003-cda-aitools|ADR-003]] | A Nix-managed config is changed on the host, not by the skill |

## Scope

### In scope

- `skills/core/cda-onboard/SKILL.md` (both modes described; `enable` points at its card).
- `skills/core/cda-onboard/scripts/audit.sh` (report + writes).
- `skills/core/cda-onboard/clients.md`: per-client table (Claude, Cursor, opencode, codex,
  antigravity): skills dir, rules file, settings / MCP file the skill may read or write.
  Source: `cdamux/docs/client-parity.md` § Kit.
- Tests under `scripts/tests/` (kit verify picks them up).
- `skills/README.md` entry; `install.sh` links it like every skill (no new flag).

### Out of scope

- `enable <module>` recipes ([[../foam/board/onboard-enable|onboard-enable]]).
- Session-start line ([[../foam/board/onboard-rerun-signal|onboard-rerun-signal]]).
- `orch.sh` honouring `[worker.projects]` ([[../foam/board/worker-readonly-allowlist|worker-readonly-allowlist]]).
- A new `cda.aitools` option for worker projects (PRD open question 2).

## Technical approach

1. **Kit / agents / foam**: `AGENTS.md` and its managed-block markers, `foam/index.md`,
   `prd/`, `plans/`; missing or stale → print `bash <kit>/skills/core/cda-agents/scripts/setup-agents.sh --type auto [--init-foam]`.
2. **Toolchain**: detect `mise.toml`, `flake.nix`, `.envrc`, `package.json`
   (`packageManager`), `Cargo.toml`; report per ADR-013 (Mise for app repos; propose the
   `mise.toml` line; never create it).
3. **Host**: run `<kit>/scripts/doctor.sh` when found; include its verdict lines.
4. **cdamux**:
   - config path `$CDAMUX_CONFIG` → `$XDG_CONFIG_HOME/cdamux/config.toml` →
     `~/.config/cdamux/config.toml`;
   - main checkout = parent of `git rev-parse --path-format=absolute --git-common-dir`
     (same as `worker_optin.rs` `main_checkout`);
   - roots: is the main checkout under a `[[projects.roots]] path`? else propose
     `path = "<parent dir>"`;
   - allow entries: from `package.json` scripts and dev dependencies (pnpm / npm / yarn
     → `<pm> install`, `<pm> build`, `<pm> run <script>` for test / e2e scripts,
     `<pm> exec <bin>` for known binaries such as `playwright`), `Cargo.toml`, `justfile`,
     `Makefile`; each candidate checked against the `validate_entry` rules (mirror in bash
     or a cdamux subcommand: PRD open question 3); entries already present are skipped;
   - mention that `orch.sh` workers ignore these entries for now.
5. **Write path (Q2a)**, in this order:
   1. `CDAMUX_AGENT_ID` set → print proposals, write nothing.
   2. Config or a parent dir resolves into `/nix/store`, or a nix-maid / home-manager
      marker → print the TOML block and a ready-to-paste prompt ("In the host config that
      deploys `cdamux/config.toml`, add …; rebuild; run `cda-onboard audit` again").
   3. Else show a unified diff, ask, then **append** the blocks (never rewrite the file:
      comments and order kept, see card `cdamux-config-preserve-comments`); re-read the
      file and check it parses (e.g. `cdamux doctor` or a `toml` load).
6. **State file**: `.cda/onboard.json` (`schema: 1`, `kit_rev`, `cdamux_version` from
   `cdamux --version`, `modules`, `audited_at`). Kit rev: `git -C <kit> rev-parse HEAD`
   for a checkout install, else the store path hash (PRD open question 6).

## Tasks

- [ ] Write `SKILL.md` (modes, boundary table, Q2a rules, worker rule) and `clients.md`
- [ ] `audit.sh`: scanners 1–4, report grouped and ranked (missing before stale)
- [ ] Allow-entry generator + `validate_entry` check
- [ ] Q2a write path with the three branches
- [ ] `.cda/onboard.json` writer
- [ ] Tests (below); `skills/README.md` entry
- [ ] Run the audit on fluffmind; paste the report in the PR

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Proposed entry opens a command runner (`pnpm exec` alone) | `validate_entry` rules + test list of refused entries copied from `worker_optin.rs` tests |
| Writing the config clobbers user comments | Append only; idempotence test; never rewrite existing lines |
| A worker writes its own permissions | `CDAMUX_AGENT_ID` branch first, test |
| Nix detection misses a manager | Unknown symlink target outside the home → treat as managed (print, don't write) |
| Bash mirror of `validate_entry` drifts | Shared fixture list, or a cdamux subcommand (open question 3) |

## Test plan

- [ ] Temp `XDG_CONFIG_HOME` + temp git repo with a `package.json` like fluffmind's →
      proposals contain the four PRD entries; appended once; second run no diff
- [ ] Config symlinked into a fake `/nix/store`-like target (path check on the resolved
      prefix) → no write, block + prompt printed
- [ ] `CDAMUX_AGENT_ID=x` → no write
- [ ] Refused entries (`pnpm`, `pnpm exec`, `npx`, `bash`, `env`) never proposed
- [ ] `.cda/onboard.json` schema fields present

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] `cda-review` on the diff
