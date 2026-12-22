# ADR-009 — cdamux session restore registry

- **Status**: accepted
- **Date**: 2026-11-05
- **Tags**: #architecture #tooling #resilience

## Context

[[ADR-004-cdamux|ADR-004]] made tmux the database: cdamux keeps no store of its own.
That also means a session is gone for good when its tmux window is killed by mistake,
when the machine reboots, or when the operator restarts every agent to load an
updated kit. Epic [#195](https://github.com/chatondearu/ai-dev-kit/issues/195)
(PRD-195) wants those sessions back on the same agent conversation. tmux cannot hold
that memory: its user options die with the server.

Issue #196 called this ADR-008; that number was already taken (graphify).

## Decision

Amends ADR-004.

1. **tmux stays the truth for what runs.** The registry is a restore snapshot only:
   nothing reads it to decide whether a session is live, its state, or the Fleet tree.
   A recorded session with no tmux session of that name is *dormant*.
2. **One JSON file per session**:
   `${XDG_STATE_HOME:-$HOME/.local/state}/cdamux/sessions/<session>.json`, with `/` in
   the name mapped to `_` (same rule as the sub-agent ledger, ADR-007). Written atomically
   (tmp file + rename). Fields: `name`, `cwd`, `agent` (config agent id or `shell`),
   `agent_session_id` (nullable), `parent` (nullable), `role` (`agent` / `shell`),
   `layout` (`single` / `horizontal` / `vertical`), `created_ts`, `updated_ts` (Unix
   seconds). Schema: `cdamux/docs/architecture.md`; code:
   `cdamux-core/src/session_registry.rs`.
3. **What is recorded**: every agent or shell session cdamux spawns or forks
   (`spawn_tmux_session_with_layout` with an agent label). Not the home session, not
   orch workers (`orch.sh` spawns those, ADR-007).
4. **Claude pre-assign**: when the agent is `claude`, spawn appends
   `--session-id <uuid v4>` (16 bytes of `/dev/urandom`, no new crate) and records it,
   so a Claude session can be resumed without any hook. Other agents' ids come from
   opt-in `SessionStart` hooks (R2, #197).
5. **Lifecycle**: closing a session from cdamux removes its file; renaming it from cdamux
   renames the file. A session killed outside cdamux, or lost with the server, keeps its
   file (that is the restore case). New spawns skip a name that has a record
   (`c-proj-2`), so a dormant snapshot is never overwritten.
6. **Fail-open**: a registry write error never fails a spawn; the status line says the
   session was not recorded.
7. **Reboot (amended 2026-11-22):** tmux starting still does not restore by itself.
   A dedicated CLI `cdamux restore --last-orch` prunes unrestorable `done`/`error`
   **agent** stubs (not finished `runs/`) then restores a live `scope=global`
   orchestrator if one exists (ADR-015: one live global), else the newest recorded
   global orch and its resumable (non-`done`) workers using registry
   `agent_session_id`. A user systemd oneshot may invoke that command (explicit
   CLI, not implicit tmux-continuum).
   `cdamux restore --all` stays an operator action and still skips `done`.
8. **Dead CLI, live tmux (amended 2026-11-22):** a recorded non-shell session whose
   pane command is a shell / `mise` / `direnv` is not treated as healthy `working`.
   Status becomes `error`, the parent is inboxed; the host is kept for restore.
   `cdamux restart` skips only `role=shell` / `agent=shell`, not `role=worker`.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| tmux-resurrect / tmux-continuum | Restores panes and scrollback, not the agent conversation; another plugin to install; saves on a timer, not on spawn |
| tmux user options only | Lost with the tmux server (reboot, `kill-server`), the exact case to cover |
| One shared registry file | Needs locking between the TUI, CLI and hooks writing at once; a per-session file needs none (same reasoning as the ledger) |
| Read the registry to build the Fleet | Two sources of truth that drift; ADR-004 keeps tmux authoritative |

## Consequences

- **Positive**: a dead session can be restored on its conversation; survives reboots;
  hook writers (JS) and cdamux share a plain JSON file.
- **Negative**: files of sessions killed outside cdamux accumulate until restored,
  forgotten, or pruned (`cdamux state gc --unrestorable`); a configured `claude`
  command that does not accept `--session-id` (a wrapper script) breaks at spawn.
- **Constraint**: tests that write the registry point `XDG_STATE_HOME` at a temp dir;
  tmux tests use a throwaway server (`cdamux/AGENTS.md`).

## Amendment 2026-12-07 — fresh conversation for a live orchestrator

Owner GO 2026-12-07 on the orch-token-workflow report (GO 2 of 7).

A long-lived orchestrator pays for its whole conversation on every turn. The only way
to shed it was to kill the session and run `cdamux orch new --global`, which mints a
new agent id: the workers lose their parent, the inbox is orphaned, Fleet shows a
second orchestrator.

- **`cdamux restart <orchestrator session> --fresh [--handoff FILE]`** restarts the
  recorded session with the **same** agent id, tmux session name, cwd, run, workers,
  inbox and launch flags (ADR-010), on a **new** conversation: the resume command is
  never used. First prompt: the orchestrator boot prompt, then the handoff.
- **Handoff file**: `$CDAMUX_HOME/handoff/<agent id>.md`, written by the orchestrator
  before it rotates (one page: live workers, open PRs, pending decisions, pointers).
  Read when present, then renamed `<agent id>.last.md` so a later rotation never
  replays it. `--handoff FILE` names another file and leaves it in place. 64 KB at most.
- **Conversation id**: the record's `agent_session_id` is replaced: a new pre-assigned
  id for claude, cleared for other clients until their session-start hook writes it (the
  existing hook; nothing new). A later plain `restore` / `restart` resumes the new
  conversation.
- **Scope**: orchestrator records only, never with `--all`. A worker is not rotated: it
  is replaced by a new worker with a short spec. A wrong target or an unreadable handoff
  is refused before the live session is killed. Self-rotation goes through the detached
  child `restart` already uses for the current session.
- **Rule**: never rotate an orchestrator with kill + `orch new --global`.

This does not take over [#479](https://github.com/chatondearu/ai-dev-kit/issues/479)
(restore P0): plain `restore` is unchanged; `--fresh` only adds a second way to start a
recorded session.

Rejected: a new `orch rotate` command (one more verb for what is a restart); clearing
the conversation in place (`/clear` typed into the pane: a body in a pane, ADR-018, and
client-specific).

## Amendment 2026-12-23 — login restores in-flight workers only

[#479](https://github.com/chatondearu/ai-dev-kit/issues/479): a login brought every
pane back, finished and idle ones included. Amends §7.

- `cdamux restore --last-orch` restores the global orchestrator, every recorded session
  reporting `working` or `needs_input` (under it or not), and the sessions above them
  (they wait on their reports). No global record does not stop the rest. `idle`,
  `blocked` and status-less sessions stay dormant; `restore <name>` revives one.
- A record without `cdamux_id` takes the status of the agent doc with the same `host`.
- The kit's tmux persist fragment sets `@continuum-restore off` (save only).

## References

- `cdamux/crates/cdamux-core/src/session_registry.rs`, `spawn.rs`, `subagent_ledger.rs`
- `cdamux/crates/cdamux-cli/src/tui.rs` (kill / rename)
- PRD: [`prd/PRD-195-cdamux-session-resume.md`](../archive/prd/PRD-195-cdamux-session-resume.md),
  plan: [`plans/PLAN-195-cdamux-session-resume.md`](../archive/plans/PLAN-195-cdamux-session-resume.md)
- Issues: [#195](https://github.com/chatondearu/ai-dev-kit/issues/195),
  [#196](https://github.com/chatondearu/ai-dev-kit/issues/196)
- [[ADR-004-cdamux|ADR-004]], [[ADR-007-cdamux-session-hierarchy|ADR-007]]
