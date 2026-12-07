---
title: "feat(kit): codex, opencode and antigravity get skills, rules and kiss"
status: backlog
priority: P2
updated: 2026-12-07
---

## Goal

The kit installs the same things for every client it claims: skills, the global rules,
kiss hooks.

## Evidence (`cdamux/docs/client-parity.md` § Kit)

- Codex: no `install.sh` skills target (`skill_dir_for`), not in the Nix
  `aiDevKit.tools` enum (`flake.nix`), no kiss hook (`cda-kiss/hooks/lib.js` has no codex
  host), `codex/README.md` says "not yet wired".
- Global rules: only `CLAUDE.md` is assembled; nothing writes `~/.codex/AGENTS.md`,
  `~/.config/opencode/AGENTS.md` or an agy equivalent; Cursor is a manual paste.
  `nix/maid.nix` links `CLAUDE.md` even when claude is not in `tools`.
- Nix `cdamux-hooks` activation passes no `CODEX_HOME` / `GEMINI_HOME`
  (`aitools/nix/cdamux-hooks-activation.nix`).
- orch PATH order (`lib/agents.sh` :18) omits codex while `cda-dev/SKILL.md` says codex
  on PATH is used; `scripts/doctor.sh` checks only cursor / claude / opencode skill dirs.
- Skills needing Claude-only features without fallback: `cda-where`, `cda-hyperfocus`
  (Claude transcripts), `cda-architecture`, `cda-standards`, `cda-grill`, `cda-explore`,
  `cda-codebase`, `cda-retro` (sub-agents / Skill tool).

## Acceptance

- [ ] `install.sh --codex` (skills + rules + kiss) and the Nix enum
- [ ] One rules file per client from `rules/*.md`
- [ ] Each Claude-only skill gets a one-line fallback or says it is Claude-only
