# Spawn with a spec

The worker does not see your chat: the spec is all it knows. Write it to a file
and pass `--prompt-file`:

```markdown
Tier: <medium, or large when the spec is on the start-high list (Escalation)>
Goal: <one sentence: what changes and why>
Scope: <repo paths it may touch>
Out of scope: <what it must not do or decide>
Acceptance: <command or check that proves it is done>
Messages: no report. Only ask, error and one done; progress goes in <report path>
Report: <what the `done` message carries: PR url, numbers, report path>
```

`Messages` is always there. The one exception is a live operation (SSH, a
cutover): `Messages: one report per phase, details in <runbook path>; every
irreversible step is an ask`. Research only: say "change nothing in the repo"
and give a report path.

```bash
cdamux worker spawn <name> --prompt-file spec.md [--agent X] [--tier small|medium|large|xxl] [--here] [--repo <path|project>] [--web] [--planner]
cdamux digest               # status / before a spawn: unread counts, due asks, your workers (live first, then dormant), ≤ 1 KB
cdamux worker ls            # live workers only: session, status, path; --all adds dormant (session gone)
cdamux worker peek <name> [--lines N]
cdamux worker kill <name> [--subtree]
cdamux worker reap          # kill your finished workers (merge.md, Killing workers)
```

A spawn without `--prompt-file`, or with an empty or blank file, is refused before
anything is created.

## Tier

`--tier` picks the model from `cda-dev/config/tiers.tsv` for the worker's
client: `small` for mechanical work (rebase and push, board sync, closing
issues), `medium` for a writer or a live operation, `large` (Claude: Opus,
effort high) for a reviewer (never lower), a planner and research. A writer at
`large` only from the start-high list or the decision table
([escalation](escalation.md)), or when the maintainer names it; any `xxl`
(Claude: Fable, effort high) only on the maintainer's word. No flag = the
configured default, so pass it.
`--model <id>` only on the maintainer's explicit GO. Restore keeps the choice.
A worker whose agent process is gone respawns at the same tier. A blocked worker stays stopped; another run follows Escalation.

## Web, planner, guard

`--web` allows web tools for that worker only: Claude WebSearch / WebFetch, Codex live
web search and sandbox network, Grok (macOS) web search / fetch and any-host proxy,
Cursor per-process WebFetch and WebSearch. Other clients are refused. Research or study
workers only (ADR-019 amendments 2026-12-07 / 12-08 / 12-14).

`--planner` (Claude workers) also allows `gh issue create` on the worker's own repo: use
it only for a planner whose spec is to file issues. Without it the guard refuses issue
creation (ADR-019 amendment 2026-12-11 (b)). Restore keeps it.

Every client runs inside the cdamux sandbox by default (`--guard=sandbox`, ADR-028): the
worktree is writable, network git goes through `cdamux worker push|fetch|pr-create`, and
no client is refused for lack of a guard. A sandboxed worker reads GitHub only when the user
config grants its project `github_read` (its preamble then names the command); otherwise put
the issue or PR text it needs in the spec, and never tell it to use `gh`. The default agent is still `claude`. `--unguarded`
is gone. `--guard=text` (the old text guard, Claude only, one release) is the maintainer's
call, like `--model`: never add it on your own.

## Worktree base

Default spawn creates a worktree + branch from a freshly fetched `origin/<default>`
(output `base=<rev>@<commit>`); a `warning:` line means the fetch failed and the
base is the local default, possibly stale. The preamble already tells the
worker how to report, verify, self-review and open a PR.
