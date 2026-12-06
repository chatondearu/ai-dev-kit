# Tailnet HTTP API (cdamuxd)

When `daemon.listen_tailnet = true`, `cdamuxd` binds HTTP **only** on the machine’s
Tailscale IPv4 address (via `tailscale ip -4`). It does not listen on `0.0.0.0`.
Set `daemon.tailnet_port` (default `7480`) in `~/.config/cdamux/config.toml`.

For tests or dev without Tailscale, set `CDAMUX_TAILNET_BIND_ADDR` to a local
address (e.g. `127.0.0.1`). Unspecified addresses (`0.0.0.0`, `::`) are refused.
If Tailscale is installed but not up (no IPv4 yet), `cdamuxd` stays alive and
retries every 15 minutes. If `tailscale` is not installed or the bind address is
invalid, it prints why and exits 0, so neither `Restart=on-failure` nor launchd
`KeepAlive` restarts it in a loop: fix it, then restart `cdamuxd`. Only a failed
bind exits 1 (retried by the supervisor).

## Authentication

Every `/v1/*` request must carry the header `X-Cdamux-Token: <token>`
([ADR-019](../../foam/decisions/ADR-019-worker-permission-boundary.md)). The token is
`CDAMUX_TAILNET_TOKEN` from the daemon environment, else the file `tailnet-token`
next to `config.toml` (`~/.config/cdamux/tailnet-token`), which `cdamuxd` mints
(0600, 64 hex chars) on first start; an empty or unreadable file stops the daemon.
Requests without it or with a different value get
`401 {"error":{"code":"unauthorized",...}}`. The
comparison is constant-time. Static dashboard assets (`/`, `/app.js`,
`/session_tree.js`, `/style.css`) stay public; the dashboard reads the token from
`localStorage.cdamux_token` (set it once in the browser console:
`localStorage.setItem("cdamux_token", "<token>")`).

The API never serves without a token. Rotation: change the variable (or delete
the file) and restart `cdamuxd`.

`POST /v1/sessions/:id/send` only types into cdamux agent sessions (tmux option
`@cdamux_id` set); a plain shell or `cdamux-nav` gets `403 {"error":{"code":"forbidden",...}}`. The token is checked before the request body is read.

## Request rules

These apply to every `/v1/*` request, with or without a token:

| Rule | Rejection |
| ---- | --------- |
| `Host` must be the bind `ip:port` or the machine's MagicDNS `name:port` (case-insensitive; the name is read once at startup from `tailscale status --json` `.Self.DNSName`, IP-only with a log line if that fails) | `421` |
| `POST` must send `Content-Type: application/json` | `415` |
| Body at most 64 KiB | `413` |
| `send` `line` must not contain control characters (newline, tab, escape, …): one line per request | `400` |

The `Host` check blocks DNS rebinding; the JSON-only `POST` means a page on another
origin cannot reach `send` without a CORS preflight, and preflights (`OPTIONS`)
get `405`.

## Endpoints

| Path | Method | Description |
| ---- | ------ | ----------- |
| `/v1/health` | GET | Daemon version and whether tmux is reachable |
| `/v1/board` | GET | Live Board projection `{v, generated_at, scope, columns, cards, counts}` (same JSON as `cdamux board snapshot`). Query `scope` is `global` (default), `project:<name>`, `orch:<id>`, or `session:<id>`. Bad scope → `400`. `POST` → `405`. Read-only: never writes foam, never appends the events journal |
| `/v1/sessions` | GET | Grouped session list (same JSON as `cdamux list --json`, without its `v` and orchestrator `scope`) |
| `/v1/sessions/:id/pane` | GET | Captured pane text (bounded tail, plain text without ANSI escapes) |
| `/v1/sessions/:id/send` | POST | Send a literal line; optional Enter. Body may set `"kind":"answer"` to reply to a pending worker ask via `cdamux msg` (resolves session → agent id, uses the worker's parent as `from`) |

`GET /v1/sessions` includes per-session `role`, `parent`, `cdamux_id`, `unread`, and
`pending_ask` when set (Fleet/web tree badges). The static dashboard nests sessions by
`parent` (same cycle/dead-parent rules as Fleet `session_forest`) and posts
`kind=answer` when the selected session has `pending_ask`.

Session `:id` is the tmux session name (URL-encode special characters).

Errors return JSON: `{"error":{"code":"...","message":"..."}}`.

## Example config

```toml
[daemon]
listen_tailnet = true
tailnet_port = 7480
```

## curl examples

Replace `100.x.y.z` with your Tailscale IP (`tailscale ip -4`).

```bash
export CDAMUX_API="http://100.x.y.z:7480"
# When CDAMUX_TAILNET_TOKEN is set on the daemon, add: -H "X-Cdamux-Token: $CDAMUX_TAILNET_TOKEN"

curl -sS "$CDAMUX_API/v1/health" | jq .
curl -sS "$CDAMUX_API/v1/board?scope=global" | jq .
curl -sS "$CDAMUX_API/v1/sessions" | jq .
curl -sS "$CDAMUX_API/v1/sessions/c-myapp/pane" | jq .
curl -sS -X POST "$CDAMUX_API/v1/sessions/c-myapp/send" \
  -H 'Content-Type: application/json' \
  -d '{"line":"status","enter":true}' | jq .
```

## Security

Exposure is limited by binding to the tailnet interface only (never `0.0.0.0`),
the request rules above, and the required shared token. `POST /v1/sessions/:id/send` types into
agent sessions only (`@cdamux_id`). `?repo=` paths are canonicalized and must resolve under a configured
project root; error bodies never echo the requested path.
