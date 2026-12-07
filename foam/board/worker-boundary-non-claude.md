---
title: "fix(cdamux): ADR-019 worker boundary for non-Claude clients"
status: in-review
priority: P1
updated: 2026-12-07
---

## Goal

A worker spawned on cursor, opencode, codex or antigravity gets the same boundary as a
Claude worker (allowlist + push to its own branch only), or cdamux refuses to spawn it.

## Evidence

- `cdamux-core/src/worker.rs` `with_worker_permissions` (:270): Claude gets
  `--permission-mode dontAsk --settings <host>.json` with the push guard; Cursor gets
  `--trust` only (its global `~/.cursor/cli-config.json` applies); every other client
  runs with its own interactive approvals, no push guard.
- orch.sh has the same split (`skills/core/cda-dev/scripts/lib/agents.sh`: opencode and
  agy unconfined, codex `--sandbox workspace-write` without a command allowlist).
- Matrix: `cdamux/docs/client-parity.md` § Worker boundary.

## Options

1. **Refuse** `worker spawn` / restore of a non-Claude worker unless an explicit
   `--unguarded` (or config `[agents.<id>].unguarded_workers = true`), printed loudly.
   Smallest, closes the hole now.
2. **Render a per-client boundary** from the same template:
   - Cursor: per-worktree `.cursor/cli.json` `permissions.allow/deny` (`Shell(git)`,
     `Write(...)`), + `beforeShellExecution` guard for `git push` (hook already wired).
   - Codex: `~/.codex/rules`-style `prefix_rule` file + `--sandbox workspace-write
     --ask-for-approval never` + `PreToolUse` deny for `git push` to another branch.
   - Antigravity: `~/.gemini/antigravity-cli/settings.json` `permissions` (`command(...)`)
     is global, not per run — needs a per-worker config dir or a `PreToolUse` guard.
   - opencode: `OPENCODE_PERMISSION` env (v1 only; v2 changed the format, see
     `opencode-v2-plugin`).
3. Option 1 now, option 2 per client later.

## Decision (owner 2026-12-07 "sécurité CLI go")

Option 3, fail closed: ADR-019 amendment 2026-12-07 (b). Default agent `claude`;
refusal unless `--unguarded` / `[agents.<id>] unguarded = true` / `ORCH_UNGUARDED=1`;
Cursor guarded through `status.js` + the push guard when its cdamux hooks are wired
(cdamux only); codex, opencode, antigravity refused (no per-run mechanism verified).

## Acceptance

- [x] Owner picks an option
- [x] No non-Claude worker runs without either a rendered boundary or an explicit opt-out
- [x] Restore keeps the same rule (`restore.rs` `guarded`)

## Follow-ups

- Per-client boundary for opencode (after `opencode-v2-plugin`), Codex (hook trust),
  Antigravity (per-run config), and orch.sh Cursor workers (guard file).
