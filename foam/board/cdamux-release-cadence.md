---
title: "chore(cdamux): periodic release step so the live build is identifiable"
status: ready
priority: P2
updated: 2026-12-23
---

**Triage 2026-12-23 — valid.** `cdamux/Cargo.toml` is still `0.0.1` and the repo has no
tag. It now also gates [[767-delete-bash-harness]] (one release with the shims).

## Goal

A documented, low-effort release step, run periodically (e.g. after a batch of cdamux
merges), so the installed build can be identified. cdamux is still packaged as
`cdamux-0.0.1` despite many shipped features.

## Release step to document

1. Bump the version: `cdamux/Cargo.toml` (`[workspace.package]`, then `Cargo.lock`),
   `cdamux/nix/package.nix` and `cdamux/nix/cda-hook.nix`.
2. Add a short changelog entry.
3. Tag the release.

## Acceptance

- [ ] The release step is documented (version bump, changelog, tag)
- [ ] The step is run once: after a rebuild, `cdamux --version` shows the new version

## Open question (maintainer)

- Cadence: after each batch of cdamux merges, on a fixed interval, or on request?
