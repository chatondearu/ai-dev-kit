# Changelog

One section per release, newest first. How to cut one: [docs/release.md](docs/release.md).

## 0.1.0

First tagged release. Earlier builds all reported `0.0.1`.

### Before upgrading

- The worker guard is `sandbox` by default. A Claude worker needs a login of its own:
  `$CDAMUX_HOME/keys/claude-oauth` (subscription token) or `$CDAMUX_HOME/keys/claude`
  (API key). Without one the client stops at its login screen
  ([client parity](docs/client-parity.md#claude-under---guardsandbox-hosts-and-login)).
- `cdamux run` needs `ORCH_GUARD=text` for Claude; the default guard is refused there.
  Another client needs `ORCH_UNGUARDED=1`, which means no boundary
  ([run](docs/run.md#agents-of-a-run)).
- `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh`, `orch-auto.sh`, `orch-cleanup.sh` and
  `headless.sh` are shims over `cdamux` (#760), kept for this release only. #767 then
  deletes the bash harness.

### Known limits

Not tested unless stated:

- `.claude`, `.codex`, `.grok` and `.agents` may be creatable in the worktree when they
  are absent at start.
- `~/.config/fluffmind/credentials.toml`, if present, would be readable in the sandbox.
- macOS has not been run
  ([card](../foam/board/macos-parity-run.md)).
- The headless `.git` residual remains
  ([ADR-019](../foam/decisions/ADR-019-worker-permission-boundary.md)).
