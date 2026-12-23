# cdamux — agent guide

Read this file first when working in `cdamux/` (in-tree until v0 extract).

## Mandatory context

1. **PRD**: [`../foam/prd/PRD-39-cdamux.md`](../foam/prd/PRD-39-cdamux.md) · v2: [`../foam/prd/PRD-41-cdamux-mission-control-tui.md`](../foam/prd/PRD-41-cdamux-mission-control-tui.md)
2. **Plan (active)**: [`../foam/plans/PLAN-41-cdamux-mission-control-tui.md`](../foam/plans/PLAN-41-cdamux-mission-control-tui.md)
3. **Plan (v0 bootstrap, archived)**: [`../foam/archive/plans/PLAN-39-cdamux-v0.md`](../foam/archive/plans/PLAN-39-cdamux-v0.md)
4. **ADR**: [`../foam/decisions/ADR-004-cdamux.md`](../foam/decisions/ADR-004-cdamux.md)
5. **Research matrix**: [`docs/research.md`](docs/research.md) — do not drop competitor rationale
6. **Architecture**: [`docs/architecture.md`](docs/architecture.md)
7. **TUI design system**: [`DESIGN.md`](DESIGN.md) — colour roles (`theme.rs`), borders, badges; no raw `Color::`
8. **GitHub**: [#40](https://github.com/chatondearu/ai-dev-kit/issues/40) · v2 epic [#58](https://github.com/chatondearu/ai-dev-kit/issues/58)

Parent kit rules: [`../AGENTS.md`](../AGENTS.md) (foam, kanban, verify scripts for kit — not all apply here).

## Product intent (one paragraph)

**cdamux** orchestrates AI agent sessions on **tmux**: spawn with chosen agent and path,
multi-root project discovery, dynamic `group_by` on sessions (epilande-style), and a
**`--pick`** mode that exits after `switch-client` for tmux popups. Optional
tailnet daemon/web later. Rust. Default session tool in `aitools/` (replaces ccmux).

## Repo layout

```text
cdamux/
  crates/cdamux-core/   # config, discover, types
  crates/cdamuxd/       # daemon (tailnet API server only; list/TUI read tmux directly)
  crates/cdamux-cli/    # user binary `cdamux`
  config/               # example TOML
  docs/                 # research, architecture, dogfood
```

## Build & test

```bash
cd cdamux
cargo build
cargo test
cargo run -p cdamux-cli -- doctor
```

Golden TUI snapshots live in `crates/cdamux-cli/tests/snapshots/`; after an intended render change run `CDAMUX_UPDATE_SNAPSHOTS=1 cargo test` and commit the diff.

**Toolchain (ADR-013 / nix-develop-shell):** run `cargo` on host PATH, activated
Mise, or `mise exec -- …` from the kit root (`mise.toml`). Do **not** wrap
routine build/test in `nix develop -c` — that saturates disk. Only after a real
`command not found` / wrong version may you use one outer
`mise exec` / `mise run`, or as last resort one `nix develop -c` batch.

## Hermetic tests (#969)

- Tests spawn with `cdamux_core::hermetic::Command`, not `std::process::Command`: it drops
  the `ORCH_*`, `CDAMUX_*` and `CDA_*` variables of a surrounding orch session, except
  `CDAMUX_HOME` (`scripts/check-hermetic-home.sh` needs its sentinel) and
  `CDAMUX_UPDATE_SNAPSHOTS`. `tests/hermetic_env.rs` enforces it.
- A test that reads these variables in-process holds `env_lock()` or `TempHome`; so does
  one that writes state or events, else it lands in another test's home.
- Never drop directories from `PATH` in-process: use `hermetic::ran_in_child_with_path`.
- Write fake executables with `hermetic::write_exe` (no ETXTBSY under load).

## Testing against tmux

A worker once killed the operator's live tmux server. Rules:

- Throwaway servers only: `TMUX_TMPDIR=$(mktemp -d)` **and** `tmux -L <name>` on
  every tmux command you type. cdamux itself calls `tmux` without `-L`, so
  `TMUX_TMPDIR` (or a `tmux` wrapper in `PATH` adding `-L <name>`) is what
  isolates the binary under test.
- Before any `kill-server`: `tmux -L <name> display -p '#{socket_path}'`; abort
  if it is not under your temp dir or contains `/default`.
- Hermetic panes (#641): before the server starts, set `SHELL=/bin/sh`, and
  `HOME` plus `XDG_CONFIG_HOME` to the temp dir. Pin `default-shell` to
  `/bin/sh`. A login shell sources `/etc/profile`, which can replace `PATH`
  and run the real `claude`. `hermetic` writes `$HOME/.profile` to put the
  test `PATH` back and to `unset PROMPT_COMMAND`, so a NixOS direnv hook cannot
  load the repo `.envrc` and block on `mise trust`. `tests/common/tmux_lab.rs`
  (`TmuxLab`) does this and runs
  `kill-server` on Drop, panics included. Socket names include the pid so
  parallel runs and leftovers do not collide.
- Never touch the default server, never `pkill -f tmux`, never `kill 0`.

## Implementation order (PLAN-39)

1. Config load + `GroupBy` / `DiscoverMode` types in `cdamux-core`
2. `cdamux list` delegating to tmux (read directly from tmux; no daemon IPC)
3. `cdamux --pick` → switch-client → exit 0
4. `discover` git repos under all roots
5. `spawn` with agent table from config
6. `cdamuxd` tailnet API server

## Conventions

- Comments in English; user-facing CLI strings English for v0 (i18n later).
- Licence: MIT OR Apache-2.0 at repo root when extracted.
- Minimize dependencies; no telemetry crates.
- Do not wire into `install.sh` or enable in `aitools` Nix by default.

## New session bootstrap

If starting cold, read [`prompts/next-agent.md`](prompts/next-agent.md) for the current sprint task.
