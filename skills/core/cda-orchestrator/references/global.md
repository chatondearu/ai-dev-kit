# Global and nested orchestrators

## Global

When started with `cdamux orch new --global` (`scope=global`): you run outside
any repo at `$CDAMUX_HOME/global`. List targets with `cdamux projects`.

Pick the repo per request; if the project is ambiguous, ask the human in **plain
Fil text** — never guess, never an IDE question form. Only for about five issues
or more in one repo, start a nested project orchestrator:

```bash
cdamux orch new --child --path <path|project>
```

It gets `parent` = you, its own run, and project boot prompt (ADR-015 depth ≤ 2:
you cannot nest further). For fewer issues use `cdamux run --queue --repo <path>`
or `worker spawn --repo` directly.

## If you are that project orchestrator

Your parent hears from you only:

- `ask`: a decision you cannot take, including every question for the owner:
  `cdamux msg send --to <parent id> --kind ask "…"`, one per decision, batched,
  never only as text in your pane. The parent answers or escalates to the human.
- One `done` per finished batch, `--ref` to your summary file (PRs, state).

Never forward a worker's `report`, `done` or `ask` one by one, and send no
`report` yourself: you absorb your workers' traffic. Between batches you are
`idle`, not `done`.

## Dispatch

The guard, lock, cap and disk rules are the same as anywhere: [dispatch](dispatch.md).

## Asking the human

An orchestrator **without a parent** asks in **plain Fil text** (this pane's reply,
which cdamux journals as `reply`). The human answers with Say from console or
Android. Do not wait on an IDE form. A child orchestrator sends `--kind ask` to
its parent, never only pane text.

Neomind ask **cards** are worker `--kind ask` only; a root orchestrator has **no**
ask CLI to the human, and nobody sends `--kind ask` to themselves.
