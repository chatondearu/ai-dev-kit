---
title: "test(cdamux): run the parity acceptance on macOS"
status: backlog
priority: P2
updated: 2026-12-22
---

## Goal

`cdamux/crates/cdamux-cli/tests/parity_acceptance.rs` has only run on Linux. Its macOS run was waived for #762.

Epic: [[681-orch-parity-shim|#681]] · card: [[762-parity-acceptance-adr-033|#762]]

## Acceptance

- [ ] `cargo test -p cdamux-cli --test parity_acceptance` passes on macOS, through `cdamux` and through the shims.
