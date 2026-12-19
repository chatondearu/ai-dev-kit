# Nix shell
Default: do not wrap commands in `nix develop`. Run bare, or via Mise/direnv; only after `command not found` for a toolchain binary (no `mise.toml`, NixOS/dotfiles repo), wrap once per batch. Details in skill `nix-develop-shell`. Missing tool: ask with the exact `mise.toml` line, never install silently.
