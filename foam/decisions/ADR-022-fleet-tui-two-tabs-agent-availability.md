# ADR-022 — Fleet TUI: two top tabs, agent availability in `[agents.<id>]`

- **Status**: accepted (2026-12-07 — owner approved the proposal on #489 and asked to
  implement all cdamux slices; `AgentEntry.enabled` kept, the table-presence fallback
  is not equivalent: it loses `command` / `resume` and breaks restore). Implemented in
  #498 (`[agents]` in Settings), #499 (two top tabs), #500 (keymap cleanup)
- **Date**: 2026-12-07
- **Amended 2026-12-23**: [[ADR-034-fleet-side-tabs-preview-and-graph|ADR-034]]: the side tabs of decision 1 are now Preview and Orch graph.
- **Tags**: #architecture #cdamux #ux

## Context

The Fleet TUI has five top tabs: Fleet, Projects, Sessions, Agents, Settings.
Projects (discovered repos, no action), Sessions (flat tmux list) and Agents
(read-only `cdamux doctor` lines) repeat the Fleet tree, the New session
picker, `cdamux projects`, `cdamux list` and `cdamux doctor`. Owner direction
(2026-12-07): keep the core as is, keep the TUI but make it simpler; a richer
app comes later (card `cdamux-rich-app`). The owner also wants a per-agent
checkbox to decide which agent kinds the pickers offer.

Today an agent is "configured" when its `[agents.<id>]` table exists
(`AgentsConfig`, `configured_agent_ids`). The same table drives
`resolve_agent_command` for spawn, `worker spawn` and restore.

## Decision

1. **Two top tabs.** The Fleet TUI keeps `1 Fleet` and `2 Settings`.
   Projects, Sessions and Agents are removed. Side tabs (Preview, Foam, Board,
   Review, Orch graph) are unchanged.
2. **One store for agent availability.** It stays in `[agents.<id>]` of
   `config.toml`. An agent kind is *available* when its table exists and its new
   optional `enabled` key is not `false` (default `true`, not written when
   `true`). No other list or file.
3. **What "available" gates.** Pickers only: the New session modal (and its
   preferred default) and the interactive agent picker of `cdamux spawn` —
   both read `configured_agent_ids`. Explicit `--agent X` and restore of a dormant
   session still resolve a disabled entry, so no live or dormant session is
   stranded and an orchestrator inheriting its CLI (ADR-010) keeps working.
4. **Default must be available.** `agents.default` must name an enabled kind;
   Settings refuses to uncheck it and `validate` rejects such a file.
5. **Settings UI.** `[agents]` lists one checkbox per `AgentsConfig` slot,
   with the resolved executable and the PATH check from `cdamux doctor`.
   Checking an absent kind writes an empty `[agents.<id>]`; unchecking writes
   `enabled = false` and keeps `command` / `resume`.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Checkbox = table presence (uncheck deletes `[agents.<id>]`) | Zero core change, but loses `command` / `resume` overrides and makes restore of that agent's dormant sessions fail (`UnknownAgent`). **Fallback if the owner wants no core field.** |
| `[ui] hidden_agents = [...]` | A second store for the same fact |
| Disabled also refused by explicit `--agent` and inheritance | Breaks running orchestrators and dormant restores for a UI preference |
| Keep Projects / Sessions tabs | They repeat the tree, the New session picker and CLI commands |
| Replace the tab row by a Settings overlay key | Loses mouse click-to-switch; two chips cost one row |

## Consequences

- **Positive**: one screen to learn plus a form; ~300 lines of tab code and 9
  snapshots go away; agent availability is visible and editable next to the
  rest of the config.
- **Negative**: one additive serde field in `cdamux-core` config
  (`AgentEntry.enabled`). Users of the Projects tab use `n` (discovered repos)
  or `cdamux projects`.
- **Constraint**: do not add a second availability store. Do not make
  `enabled = false` block restore. `codex` (a client name per ADR-011) has no
  `[agents.codex]` slot; adding it is a separate config change.

## References

- Card: [[../board/fleet-ui-simplify|fleet-ui-simplify]] · later app: [[../board/cdamux-rich-app|cdamux-rich-app]]
- Code: `cdamux/crates/cdamux-cli/src/app_tabs.rs`, `tui.rs`, `settings_form.rs`;
  `cdamux/crates/cdamux-core/src/lib.rs` (`AgentsConfig`, `AgentEntry`),
  `spawn.rs` (`configured_agent_ids`, `resolve_agent_command`)
- [[ADR-004-cdamux|ADR-004]], [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]], [[ADR-011-cdamux-unified-state-model|ADR-011]], [[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]], [[ADR-021-cdamux-live-board|ADR-021]]
- PRD: [[../prd/PRD-41-cdamux-mission-control-tui|PRD-41]], [[../prd/PRD-75-cdamux-keymap-settings-form|PRD-75]]
