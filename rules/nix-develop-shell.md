# Nix development shell (global user rule)

**Default: do not use `nix develop`.** It saturates disk when agents wrap every
command. Follow skill **nix-develop-shell** (ADR-013, amended 2026-12-10):

1. Run bare on host PATH / direnv / activated Mise first.
2. Never wrap `git`/`gh`/OS tools just because `flake.nix` exists.
3. Pick the manager by repo kind, once per batch:
   - repo has `mise.toml` → Mise (activated, or **one** outer
     `mise exec -- …` / `mise run …`);
   - no `mise.toml` and a NixOS / dotfiles / micro-tool / script repo →
     `nix shell` / `nix develop -c …`, only after `command not found` (or wrong
     version) for a **toolchain** binary (`cargo`, `node`, `pnpm`, …);
   - app repo without `mise.toml` → propose creating one; the owner approves.
4. Batch toolchain steps in **one** develop/mise wrap — never a fresh develop
   per small command.
5. Tool missing → never install it silently: ask the owner with the exact
   `mise.toml` line to add (cdamux worker: `--kind ask`), and add it in the PR
   only after approval. Kit dependencies come from the kit Nix package, never
   from the project toolchain.

```bash
# Prefer
bash scripts/verify.sh
cargo test -p cdamux-cli

# Repo pins tools in mise.toml
mise run verify

# Last resort (no mise.toml, or Mise cannot provide the tool)
nix develop -c bash scripts/verify.sh
```
