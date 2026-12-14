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

Option 1 now (option 3 path), fail closed: ADR-019 amendment 2026-12-07 (b). Default
agent `claude`; every other client refused unless `--unguarded` /
`[agents.<id>] unguarded = true` / `ORCH_UNGUARDED=1`. An opted-in Cursor worker keeps a
best-effort hook guard (`status.js` + push guard), not a boundary (orchestrator decision
on the review of #503: the worker can disarm it, and it is no allowlist).

## Acceptance

- [x] Owner picks an option
- [x] No non-Claude worker runs without either a rendered boundary or an explicit opt-out
- [x] Restore keeps the same rule (`restore.rs` `guarded`)

## Follow-ups

Owner 2026-12-08: one PR per CLI, guarded only when (a) allowlist, (b) own-branch push
guard, (c) writes in the worktree, (d) guard not disarmable, (e) web only with `--web`,
(f) no secret reads all hold.

- [x] Codex: guarded, ADR-019 amendment 2026-12-08 (#504; own `CODEX_HOME`: sandbox
  profile, `-a never`, fail-closed `PreToolUse` guard, git only in the sandbox, network
  through the `cdamux worker push|fetch|pr-create` helpers).
- [x] opencode: documented and kept refused, ADR-019 amendment 2026-12-08 (b): no OS
  sandbox in opencode (v2.4.6 / v1.19.6), so (c), (d), (f) cannot hold.
- [x] opencode on the same cdamux wrapper, rendered and tested without the binary (guard
  plugin, default-deny `permissions` + `policies`, `api.anthropic.com` only, version gate
  ≥ 2.4.6), still refused: ADR-019 amendment 2026-12-08 (d).
- [ ] opencode live check by the owner (`opencode_live_check_under_the_cdamux_sandbox`,
  ignored test), then flip to guarded (`GUARDED_CLIENTS`).
- [x] Cursor → Grok Build: new agent id `grok`, guarded on macOS under the cdamux OS sandbox
  (proxy, broker, Seatbelt; ADR-019 amendment 2026-12-08 (c)). Legacy `cursor` stays
  refused (`unguarded = true` keeps working).
- [ ] `grok` on Linux (bubblewrap renderer for the same spec)
- [ ] `grok` run live once nix-beam ships it (profile mach services, `dontAsk` / `failClosed`)
- [x] Antigravity on the same cdamux wrapper, rendered and tested without the binary
  (`HOME` = sandbox home, `strict` settings + `command(…)` rules, `PreToolUse` guard hook,
  Gemini API key), still refused: ADR-019 amendment 2026-12-08 (e).
- [ ] Antigravity live check by the owner (`antigravity_live_check_under_the_cdamux_sandbox`,
  ignored test), then flip to guarded (`GUARDED_CLIENTS`).

## Seen again (2026-12-14)

Cursor workers on that run still spawned only with `--unguarded`, and that
path does not write the git record, so `worker fetch` / `worker push` refuse.
Full list: [[cursor-grok-worker-parity]]. Grok on Linux stays the open
follow-up above; do not track it on both cards.
