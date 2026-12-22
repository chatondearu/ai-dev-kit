# PRD-513 — feat(cdamux): agent account per worker (several Claude/Codex accounts at once)

- **Status**: approved
- **GitHub**: [#513](https://github.com/chatondearu/ai-dev-kit/issues/513)
- **Date**: 2026-12-09
- **Tags**: #product #cdamux

## Problem

Every cdamux worker runs on the one agent login of the host: the Claude login of the
caller's `CLAUDE_CONFIG_DIR` (else `~/.claude`), the Codex `auth.json` the worker's own
`CODEX_HOME` links to. A user with two accounts (work and personal, or two seats) cannot
run workers on both at the same time, nor send one worker to the account that still has
quota. Orca offers a global account switch (`orca account select`); cdamux has nothing.

Claude Code already keeps one login per config dir (macOS keychain entry suffixed per
`CLAUDE_CONFIG_DIR`), so an account is a config dir; Codex keeps it in `auth.json`.

## Goals

- [ ] Start a worker on a chosen account; several accounts live at once.
- [ ] Keep the account across `cdamux restore` (a conversation lives in its account's config dir).
- [ ] One command prepares a usable account dir; cdamux never handles credentials.
- [ ] See and pick the account in Fleet and the New session modal.
- [ ] Same for Codex workers.

## Non-goals

- Automatic failover to another account when one hits a rate limit.
- cdamux running the login, reading or storing credentials.
- Accounts for Cursor, opencode, grok, Antigravity, pi.
- A per-account usage dashboard.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Maintainer with two Claude accounts | Runs a review worker on the personal account while the work account's orchestrator keeps going |
| Orchestrator | Spawns children that inherit its account unless told `--account` |
| Maintainer after a reboot | `cdamux restore` brings each worker back on the account it ran on |

## Requirements

### Functional

- [ ] Config: `[agents.claude.accounts]` maps a label to a config dir (`~` expanded) and `default_account = "<label>"` on `[agents.claude]` names the default; same shape under `[agents.codex]` (label → Codex home holding `auth.json`). No accounts configured = today's behaviour.
- [ ] `--account <label>` on `cdamux spawn` and `cdamux worker spawn`. Without it: the caller's account (ADR-010 inheritance), else the configured default, else today's behaviour.
- [ ] Claude: the worker command sets `CLAUDE_CONFIG_DIR=<dir>` for that worker only, after the ADR-019 boundary is rendered; the client stays `claude`.
- [ ] Codex: `with_codex_boundary` links the chosen account's `auth.json` instead of the user's.
- [ ] Unknown label or missing dir: refused before anything is spawned.
- [ ] The account is recorded on the agent state doc (next to `web`, `unguarded`, `launch_flags`) and restore relaunches with it.
- [ ] `cdamux account add <label> <dir>` links shared `skills/`, `CLAUDE.md`, `settings.json`, `agents/` from the primary config dir, wires the cdamux hooks, registers the label, prints the manual login command. `cdamux account list` shows label, dir, default, logged-in presence check.
- [ ] Fleet shows each worker's account; the New session modal offers an account dropdown.

### Non-functional

- [ ] The ADR-019 boundary is not widened by an account dir: its `settings.json` allow rules are neutralised or the account is refused (ADR-019 amendment).
- [ ] Tests never touch the live config dir (temp `HOME` / `CLAUDE_CONFIG_DIR`, as PLAN-213).
- [ ] Old state docs and registries load unchanged (`serde(default)`).

## Related project memory

- ADRs: [[../decisions/ADR-019-worker-permission-boundary|ADR-019]] (worker boundary, Codex own `CODEX_HOME`), [[../decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] (inheritance), [[../decisions/ADR-009-cdamux-session-restore-registry|ADR-009]] (restore), [[../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] (agent availability, New session modal)
- Plans: [[../plans/PLAN-213-cdamux-nix-hooks|PLAN-213]] (`cdamux-hooks wire` per config dir)
- Code: `cdamux/crates/cdamux-core/src/worker.rs` (`with_worker_permissions`, `with_codex_boundary`, `spawn_worker`), `restore.rs` (`guarded`), `lib.rs` (`AgentsConfig`, `AgentEntry`), `client_name.rs`

## Open questions

1. How an account dir's `settings.json` allow rules merge with the rendered `--settings` (answered in #514, recorded as an ADR-019 amendment).

## Success metrics

- Two workers on two accounts at the same time, each confirmed with `/status`.
- `cdamux restore` relaunches each worker on its recorded account.
- Unknown account refused; Fleet tracks a non-default-account worker; existing boundary tests green.

## Implementation pointer

Children: [[../archive/plans/PLAN-514-cdamux-claude-account-per-worker|PLAN-514]] (first, tracer bullet), [[../archive/plans/PLAN-515-cdamux-account-add-list|PLAN-515]], [[../archive/plans/PLAN-516-cdamux-account-in-fleet|PLAN-516]], [[../archive/plans/PLAN-517-cdamux-codex-account|PLAN-517]]. 515–517 are blocked by 514.
