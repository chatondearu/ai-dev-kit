---
title: "fix(cdamux): login restore must not revive done or idle workers"
status: ready
priority: P0
updated: 2026-12-05
github_issue: 479
---

## Goal

Login restore brings back the live global orch and in-flight workers only — never `done`/`error`, not every idle leftover.

## Acceptance

- [ ] Host oneshot `cdamux-restore-dormant` runs `cdamux restore --last-orch` (not `--all`)
- [ ] Continuum / `tmux.persist` restore does not revive `status=done` panes
- [ ] `--last-orch` skips idle leftovers; `is_done_record` sees `done` without `cdamux_id`
- [ ] After login: global orch + in-flight workers only

## Notes

Retro `/tmp/orch-restore-boot.md`. ADR-009 §7, `cdamux/docs/restore.md`, `is_done_record`. Neonix `dev/aitools.nix` L76–84 is a host patch, not this repo. Related shipped: #415.
