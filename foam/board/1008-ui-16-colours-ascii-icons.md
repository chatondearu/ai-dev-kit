---
title: "feat(cdamux): 16-colour table and ascii_icons (UI redesign slice 3)"
status: done
priority: P2
updated: 2026-12-24
github_issue: 1008
blocked_by: [1006]
---

## Goal

The TUI stays readable in a 16-colour terminal and in a font without the status glyphs. Left over from #786.

Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign]] § Slice 3 · brief: issue body

## Acceptance

- [ ] Unit tests on the choice between truecolor, 256 and 16 colours, and on the roles that must differ in 16.
- [ ] With `ascii_icons = true`, Fleet and graph snapshots contain no status or node glyph outside ASCII.
- [ ] With the default, existing snapshots do not change.
- [ ] `cdamux/DESIGN.md` documents both tables; `bash scripts/verify.sh` green.
