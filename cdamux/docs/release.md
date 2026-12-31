# Release cdamux

Run on request, after a batch of cdamux merges. The maintainer approves before any tag.

## 1. Release PR

1. Pick the version (0.x semver): minor for a new feature or a changed default, patch for
   fixes only.
2. Set it in `cdamux/Cargo.toml`, `[workspace.package]`. Both Nix packages read it there.
3. Run `cargo build` in `cdamux/` to refresh `Cargo.lock`.
4. Add a section at the top of [`CHANGELOG.md`](../CHANGELOG.md): what to do before
   upgrading, then known limits. The section is the release notes: use absolute links,
   pinned to the new tag (they resolve once the tag is published).
5. `bash scripts/verify.sh`, then open the PR.

## 2. After the merge (maintainer)

The tag is `cdamux-vX.Y.Z` (the repository holds more than cdamux). Put the version in
place of `X.Y.Z`; the notes are that changelog section, saved to a file.

```sh
git switch main
git pull --ff-only
grep -x 'version = "X.Y.Z"' cdamux/Cargo.toml   # no output: stop, HEAD is not this release
git tag -a cdamux-vX.Y.Z -m "cdamux X.Y.Z"
git push origin cdamux-vX.Y.Z
gh release create cdamux-vX.Y.Z --verify-tag --title "cdamux X.Y.Z" --notes-file notes.md
```

## 3. Check the installed build

Rebuild the system, then:

```sh
cdamux --version           # cdamux X.Y.Z (commit <12 hex>)
readlink -f "$(command -v cdamux)"   # /nix/store/…-cdamux-X.Y.Z/bin/cdamux
cdamux doctor              # warns when the kit checkout has newer cdamux/ commits
```

The commit comes from the Git checkout (`cargo`) or from the flake (Nix); `-dirty` marks
uncommitted changes, `unknown` a source without Git. `doctor` finds the checkout through the
`cda-kanban` skill link `install.sh` writes for any agent, and reads local commits only.
