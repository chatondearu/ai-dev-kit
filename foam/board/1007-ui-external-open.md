---
title: "feat(cdamux): open foam files in an external app, [open] setting (UI redesign slice 2)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1007
blocked_by: [1006]
---

## Goal

`e`, `E` and a click on a foam path open the document in the app chosen in `[open]`, Fluffmind by default.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 2 · brief: issue body

## Acceptance

- [x] Tests cover each `app` value, the fallback when `fluffmind open` fails, and a missing `foam/`.
- [x] A path outside the known projects is refused; shell characters are plain text (tests).
- [x] An opener that does not return never freezes the TUI.
- [x] Settings edits and saves both keys; a config without `[open]` still loads.
- [x] Help, example config and docs updated; `bash scripts/verify.sh` green.
