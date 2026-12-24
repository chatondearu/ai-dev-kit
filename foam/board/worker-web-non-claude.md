---
title: "fix(cdamux): --web means the same for every worker client"
status: in-review
priority: P1
updated: 2026-12-24
---

## Goal

`worker spawn --web` (#491, ADR-019 amendment 2026-12-07) either controls web access for
every client or is refused where it cannot.

## Evidence

- `worker.rs` `worker_settings_json`: `web` only adds `WebSearch` / `WebFetch` to the
  Claude allowlist. For cursor / opencode / codex / antigravity `--web` is accepted,
  recorded `web: true`, prints `web=on`, and changes nothing — and those clients have
  web tools on by default (Codex `web_search = "cached"` by default; agy `search_web` /
  `read_url`; Cursor `WebFetch`; opencode `webfetch`). So "no `--web`" does not mean
  "no web" outside Claude.
- Matrix: `cdamux/docs/client-parity.md` § Worker boundary.

## Options

1. Refuse `--web` for non-Claude clients and print that their web access follows the
   user's own config (honest, tiny).
2. Map it: Codex `-c web_search="disabled"` unless `--web`; Cursor `permissions.deny`
   `WebFetch(*)`; agy `permissions.deny` `read_url(*)` + `PreToolUse` deny on
   `search_web`; opencode `permission.webfetch = deny`. Depends on
   `worker-boundary-non-claude` option 2.

## Decision (owner 2026-12-07 "sécurité CLI go")

Option 1 (ADR-019 amendment 2026-12-07 (b)): `--web` is refused for every client but
Claude, even with `--unguarded`. Non-Claude workers are refused unless unguarded; then
their web access follows the user's own config (an opted-in Cursor worker without
`--web` also has its tools named `*web*` denied by `status.js`, best effort).

Update 2026-12-08 (ADR-019 amendment 2026-12-08): Codex workers are guarded and `--web`
is mapped for them (`web_search = "live"` + sandbox network on; default disabled / off).

Update 2026-12-14 (ADR-019 amendment 2026-12-14): Grok (macOS) already mapped `--web`
(`--disable-web-search` off, `WebFetch(*)`, proxy any host). Cursor (`cursor-agent` /
`agent`, the same Grok Build CLI on 2.0.15) maps it per process when `--unguarded`:
`GROK_WEB_FETCH` and `--allow`, or `--disable-web-search` without the flag. The hook
still denies tools named `*web*` unless the agent record has `web: true`. Not a
boundary. Other clients stay refused. Grok on Linux stays refused (no sandbox).
Other Cursor/Grok gaps from 2026-12-13/14: [[cursor-grok-worker-parity]] item 5.

## Acceptance

- [x] Owner picks an option
- [x] `web=on/off` printed at spawn matches what the worker can actually do
