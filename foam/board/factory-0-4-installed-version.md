---
title: "feat(cdamux): show the commit of the installed binary and warn when it is behind"
status: in-review
priority: P2
updated: 2026-12-31
---

## Goal

Anyone can see that a merged fix is not installed yet. Today `cdamux --version` only prints the
release number ([[cdamux-release-cadence]] covers releases, not the commits between them).

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.4 · tier `medium`

## Acceptance

- [ ] `cdamux --version` prints the release and the commit it was built from, for a Nix build
      and for a `cargo` build
- [ ] A build with no known commit says so
- [ ] `cdamux doctor` warns when the local kit checkout has newer `cdamux/` commits
- [ ] No network call
- [ ] `bash scripts/verify.sh` green
