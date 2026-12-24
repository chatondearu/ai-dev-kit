# cdamux

Rust orchestrator for **AI coding agent sessions on tmux**: spawn, classify, group,
and pick sessions — with multi-root project discovery, a default **ratatui** dashboard (`cdamux`), and popup-friendly `--pick`.

**Status**: bootstrap / v0 in progress. Lives **in-tree** under [ai-dev-kit](https://github.com/chatondearu/ai-dev-kit) until functional; then [extract](docs/extract-repo.md) to its own repo (ADR-004).

## Documentation

| Doc | Purpose |
| --- | ------- |
| [docs/research.md](docs/research.md) | Competitor matrix & operator requirements |
| [docs/architecture.md](docs/architecture.md) | Daemon, CLI, API sketch |
| [docs/dogfood.md](docs/dogfood.md) | Manual test checklist |
| [docs/release.md](docs/release.md) | Release step; [CHANGELOG.md](CHANGELOG.md) |
| [AGENTS.md](AGENTS.md) | Instructions for coding agents |
| [../foam/prd/PRD-39-cdamux.md](../foam/prd/PRD-39-cdamux.md) | Product requirements |

## Build

```bash
cargo build
cargo test
./target/debug/cdamux doctor
```

Example config: copy `config/cdamux.example.toml` to `~/.config/cdamux/config.toml`.

## tmux popup

```tmux
bind-key -n M-p display-popup -E -w 80% -h 75% "cdamux"
```

Minimal skim picker only: `cdamux --pick` (exits right after attach).

## tmux navigator

`cdamux nav` opens (or toggles) a dedicated `cdamux-nav` session with the Fleet
tree. It never splits or `join-pane`s into agent sessions — only `switch-client`.
`Enter` focuses the selected live session; `q` returns to the previous session;
`?` shows help. Alt-P popup above is unchanged.

From 160 columns the tree keeps 38 columns and the graph of the selected row fills
the rest: a click selects a card, `v` switches between all projects and the
selection, `p` pins the focus.

```tmux
bind-key -n M-n run-shell "cdamux nav --client '#{client_name}'"
```

`cdamux sidebar` is deprecated and prints a redirect to `cdamux nav`.

## Licence

MIT OR Apache-2.0 (to be added at extract); see ai-dev-kit policy until then.

## Related kit pieces

- **cdamux** is the default in [`aitools/`](../aitools/README.md) (`nix build .#cdamux`).
