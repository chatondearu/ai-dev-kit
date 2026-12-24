# Session: board index, retro, rotation

## Board index (dispatch turns only)

Foam is SoT (`foam/board/`, ADR-016). The global resume file is a **cache**
(`$CDAMUX_HOME/board-index.json`, written by #407) — never treat it as
authoritative.

1. If `cdamux` is on `PATH`, refresh when the command exists. Missing command
   or missing foam in a project is not a crash:
   `cdamux board refresh >/dev/null 2>&1 || true`
2. If `$CDAMUX_HOME/board-index.json` exists, read it (`cat` / `jq`) for Ready /
   in-progress / blockers across projects.
3. If the file is absent, a project has no `foam/board/`, or refresh is
   unavailable: glob that repo's `foam/board/*.md` (skip `README.md` and `_*.md`).
   Do not call GitHub Projects.

Per-repo Ready listing does not require cdamux (`cda-kanban` `foam-board.sh`).

## Session retro

Do not audit, diagnose, or edit a repo in this pane. Git that changes branch or
history, sudo, screenshots, and reading product source to fix a bug go to a
worker. `git fetch` and `git pull --ff-only` stay here (Hard rules). After a long session
(missed replies, cap full, or you were about to do that work), spawn one
worker whose spec says: read and follow `skills/core/cda-orch-improve/SKILL.md`.
Then end the turn.

## Rotate this conversation

When the client announces a compaction, or at a natural break (end of a batch,
end of the day), write a handoff of one page at most to
`$CDAMUX_HOME/handoff/<your agent id>.md`: live workers and what each waits
for, open PRs, decisions pending from the maintainer (a child orchestrator: its
parent id and its open asks to the parent). Then, as the last call of
the turn:

```bash
cdamux restart <your tmux session> --fresh --force
```

Same agent id, session name, inbox and workers; a new conversation that starts
from the boot prompt plus the handoff (ADR-009). Never rotate with
`worker kill` + `orch new --global`: that mints a new id and orphans every
worker.
