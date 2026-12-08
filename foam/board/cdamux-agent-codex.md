---
title: "feat(cdamux): codex as a spawnable agent ([agents.codex])"
status: in-review
priority: P2
updated: 2026-12-08
---

## Goal

`cdamux spawn` / `worker spawn --agent codex` / restore / Fleet Settings / doctor handle
codex like the other product clients.

## Evidence

- `lib.rs` `AgentsConfig` (:538) has no `codex` field; `spawn.rs` `agent_entry` (:42) and
  `AGENT_IDS` (:526) skip it → `--agent codex` fails "unknown agent".
- Yet codex is a product name (`client_name.rs`), has hooks (`cdamux-hooks wire_codex`),
  tier rows (`tiers.rs` `-m`) and a first-prompt rule (`worker.rs` :159).
- Missing pieces: config slot + default, `agent_entry`, `AGENT_IDS`, Settings row
  (`settings_form.rs` :224), doctor list (`main.rs` :1964), resume default
  (`codex resume {id}`; id from `SessionStart` `session_id`), snapshot updates.

## Acceptance

- [x] `[agents.codex]` parses; picker, Settings and doctor list it (snapshots updated)
- [x] Restore resumes a recorded codex conversation (`codex resume {id}`; not run live)
- [x] Workers on codex get the boundary chosen in `worker-boundary-non-claude`: ADR-019
  amendment 2026-12-08 (own `CODEX_HOME`, guarded)
