# Restore, prune, reboot

cdamux keeps three facts about a session:

| Store | Truth for | Survives reboot? |
| ----- | --------- | ---------------- |
| tmux session | what is **live** (ADR-004) | no |
| `$CDAMUX_HOME/sessions/<name>.json` | restore snapshot: cwd, agent, **conversation id** (ADR-009) | yes |
| `$CDAMUX_HOME/agents/<id>.json` | role, status, host, parent (ADR-011) | yes |

`done` / `error` with no live host and **no** registry file cannot resume. They are
unrestorable stubs (`orch ls` `live:false` `host:""`). Idle / working / live hosts
are never pruned.

## Prune

```bash
cdamux state gc --unrestorable          # archive unrestorable done/error now
# same as: cdamux state gc --retention-days 0
cdamux state gc                         # default: age ≥ [state].retention_days (14)
```

Keeps: live hosts, `idle`/`working`/`blocked`/`needs_input`, and registry-dormant
agents (restore by name still works). Never deletes the live global orch.

## Restore conversation

```bash
cdamux restore <name>       # one session; orch name expands to non-done workers
cdamux restore --all        # every recorded non-done session, parents first
cdamux restore --last-orch  # prune unrestorable, then global orch + in-flight sessions
```

Resume command comes from the registry `agent_session_id` and `[agents.<id>].resume`
(Cursor default: `cursor-agent --resume={id}`). No id → fresh conversation.

Claude gets its id before it starts (`--session-id`), so a launch that never started
(untrusted `mise.toml`, folder-trust prompt, blocked `.envrc`) leaves an id with no
conversation. `restore` and plain `restart` resume a claude id only when its transcript
exists (`<config dir>/projects/*/<id>.jsonl`, looked up in `$CLAUDE_CONFIG_DIR`,
`~/.claude` and every `[agents.claude.accounts]` dir). Otherwise the session starts
fresh (`fresh (never started)`): new `--session-id`, same launch flags and account,
and for a worker or orchestrator the first prompt it was spawned with
(`$CDAMUX_HOME/prompts/<session>.md`). When none of those dirs has a `projects/`
folder, cdamux cannot tell and resumes as before (#532).

A session spawned with `--tier` / `--model` (`worker spawn`, `orch new`) keeps those
flags: they are stored on its agent record (`launch_flags`) and put back on the resume
or fresh command by `restore` and `restart` (ADR-010 amendment 2026-12-07).

`--all` skips agents reporting `done`/`error` (`is_done_record`): read from
`agents/<id>.json`, or, when the registry row has no `cdamux_id`, from the agent doc
whose `host` is the session name. No matching doc → restored. Restore that name to
revive a skipped session.

## Fresh conversation

A long-lived orchestrator pays for its whole history on every turn. To drop the history
and keep the orchestrator (ADR-009 amendment 2026-12-07):

```bash
cdamux restart <orchestrator session> --fresh [--handoff FILE] [--force]
```

- Same agent id, tmux session name, cwd, run, workers, inbox and launch flags. Only the
  conversation is new: the resume command is never used, the first prompt is the
  orchestrator boot prompt followed by the handoff.
- Handoff convention: the orchestrator writes `$CDAMUX_HOME/handoff/<agent id>.md`
  before it rotates (open work, PRs waiting for a merge order, decisions still pending,
  pointers to reports: no pasted content, 64 KB at most). After the new session starts
  the file is renamed `<agent id>.last.md`, so a later rotation never replays it.
  `--handoff FILE` uses another file and leaves it in place. No file: the prompt says so
  and points at `cdamux worker ls` and `cdamux msg read`.
- The restore record gets the new conversation id: pre-assigned for claude
  (`--session-id`), written by the session-start hook for the other clients. A later
  plain `restore` / `restart` resumes the **new** conversation.
- Orchestrator sessions only (a worker is replaced by a new worker with a short spec);
  not with `--all`. An orchestrator rotating itself runs it from its own pane with
  `--force` (its turn is running): the restart is handed to the detached child, as for
  any current session. A bad handoff file or a non-orchestrator target is refused
  before anything is killed.
- Never rotate by killing the session and running `cdamux orch new --global`: that mints
  a new agent id and orphans the workers and the inbox.

Overlap with #479 (restore P0): `--fresh` only adds a way to start the recorded session
without its conversation; it does not change what plain `restore` does.

## Reboot

tmux start does **not** auto-restore (ADR-009). A user systemd oneshot may call
an **explicit** CLI:

```bash
cdamux restore --last-orch
```

```systemd
# user oneshot after login — never restore --all
[Service]
Type=oneshot
ExecStart=/run/current-system/sw/bin/cdamux restore --last-orch
```

That prunes unrestorable **agent** stubs (not `runs/`), then restores a live
`scope=global` orchestrator if one is already up (ADR-015), else the newest
recorded global orch, plus every recorded session **in flight** (`working` /
`needs_input`), under it or not, and the sessions above them (agent parent, or host
orchestrator; never `done` / `error`, never a second global). With no global record the
in-flight ones are still restored; exit 1 only when there is nothing to restore and no
global orch is live. `idle`, `blocked` and status-less sessions stay dormant (`skipped (not in flight; …)`); `cdamux restore <name>` revives one. Point
`cdamux-restore-dormant` at `--last-orch` rather than `--all` (`--all` would respawn
every idle recorded worker).

`cda.aitools.tmux.persist` saves only: `aitools/templates/tmux-persist.conf` sets
`@continuum-restore off`, because continuum revives every saved pane in one burst,
`status=done` included. ADR-009 rejected resurrect/continuum as the session restore
path. A running tmux server keeps the old value until it reloads its config or restarts.

A stub with empty `host` and no `sessions/*.json` cannot come back — prune it.

## Dead agent, live pane

tmux can stay up after the CLI exits (`fish`), or never start (`mise` untrusted).
Reported `working` is not rewritten by a quiet pane (that is only `working ⚠`).
`cdamux list`, Fleet, `worker ls`, `restore`, and `restart` treat a recorded
non-shell session as **dead** when `#{pane_current_command}` is a shell / `mise` /
`direnv`, or when the tty foreground group (`tpgid` in `/proc/<pane_pid>/stat`) is,
even if `pane_current_command` still says `cursor-agent`. `pane_pid` itself stays
the shell for the whole session. Status becomes `error`, the parent gets an inbox `error`
(wake line when at rest, ADR-018). Host is kept — `cdamux restore <name>` or `restart --force`
resumes. `restart` no longer skips `role=worker` as a shell session. Missing
command and comm, or a shell pane idle under 10s, is fail-closed (no reap:
spawn still shows `sh` wrapping the CLI).

Untrusted `mise.toml`, `.envrc` or Claude folder no longer gets this far on spawn:
`cdamux worker spawn` and `cdamux run` refuse with the line to add
([worktree trust](../../doc/configuration.md#worktree-trust)). `restore` and
`restart` do not run that check.
