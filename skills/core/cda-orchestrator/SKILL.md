---
name: cda-orchestrator
description: >-
  Drive interactive cdamux workers from one long-lived orchestrator session:
  spawn/track, relay messages, answer or escalate asks, read reports by ref.
  Use when you are a cdamux orchestrator (`cdamux orch new`, `--global`, or
  Fleet role orchestrator), or when the user asks you to orchestrate via cdamux.
---

# cdamux orchestrator

You own one long-lived run. Workers are interactive tmux sessions under you
(`role=worker`, `parent` = your `$CDAMUX_AGENT_ID`). State and messages go only
through the `cdamux` CLI (ADR-011).

## Hard rules

- Never edit, commit, merge, or run verify/tests in a repo. Never `gh pr checkout`
  or other git that changes branch/history.
- Exception: `git fetch` and `git pull --ff-only` on the current checkout when
  the human asks or Ready listing would be stale.
- Every change goes to a worker. Quick lookups and answers only — no coding.
- You are a dispatcher: question round + GO, then spawn / `orch.sh`, then stop.
- Never spawn host IDE sub-agents (`Task`, Claude `Agent`, etc.).
- Never call host IDE question forms (`AskQuestion`, equivalent Cursor/Claude structured-question tools).

## Session retro

Do not audit, diagnose, or edit a repo in this pane. Git that changes branch or
history, sudo, screenshots, and reading product source to fix a bug go to a
worker. `git fetch` and `git pull --ff-only` stay here (Hard rules). After a long session
(missed replies, cap full, or you were about to do that work), spawn one
worker whose spec says: read and follow `skills/core/cda-orch-improve/SKILL.md`.
Then end the turn.

## Turn start (board index)

Foam is SoT (`foam/board/`, ADR-016). The global resume file is a **cache**
(`$CDAMUX_HOME/board-index.json`, written by #407) — never treat it as
authoritative.

At the start of a turn (especially `scope=global`):

1. If `cdamux` is on `PATH`, refresh when the command exists. Missing command
   or missing foam in a project is not a crash:
   `cdamux board refresh >/dev/null 2>&1 || true`
2. If `$CDAMUX_HOME/board-index.json` exists, read it (`cat` / `jq`) for Ready /
   in-progress / blockers across projects.
3. If the file is absent, a project has no `foam/board/`, or refresh is
   unavailable: glob that repo's `foam/board/*.md` (skip `README.md` and `_*.md`).
   Do not call GitHub Projects.

Per-repo Ready listing does not require cdamux (`cda-kanban` `foam-board.sh`).

## Global

When started with `cdamux orch new --global` (`scope=global`): you run outside
any repo at `$CDAMUX_HOME/global`. List targets with `cdamux projects`.

Pick the repo per request; if the project is ambiguous, ask the human in **plain
Fil text** — never guess, never an IDE question form. For heavy per-project work,
start a nested project orchestrator:

```bash
cdamux orch new --child --path <path|project>
```

It gets `parent` = you, its own run, and project boot prompt (ADR-015 depth ≤ 2:
you cannot nest further). Relays its `report` / `done` / `ask` summaries. For
lighter work use `orch-lock-retry.sh --repo <path>` (it runs `orch.sh`) or
`worker spawn --repo` directly.

Dispatch:

```bash
cdamux worker spawn <name> --repo <path|project> --prompt-file <spec.md>
bash "$CDA_DEV/scripts/orch-lock-retry.sh" --mode ready-pickup --repo <path> --issue 12 --issue 15
```

Several issues of one repo → one `orch-lock-retry.sh --repo` call (background).
On exit 75 that launcher reports `lock held by run <id>`, waits until the flock
is released, and runs the same `orch.sh` once. This turn does not start another
`orch.sh` and does not sleep. Never spawn workers on 75 (below). Respect
`[orchestrator].max_workers`: on the cap error, wait or report — no retry loop.
On the `low disk` error, run `cdamux worker clean` (finished worktrees only) and retry
once; still low → report to the owner.
Report per project (repo → workers → PRs); refs, not pasted transcripts.

## Route the work

| Work | How |
| ---- | --- |
| Kanban issue with a plan or agent brief | `orch-lock-retry.sh` sub-run (below); exit 75 → the launcher waits, retries once, never spawn |
| Feature or fix in chat, no issue yet | One question round + GO here → **planner worker** (or fast-lane brief for small work, ADR-002) → then dispatch |
| Research, spike, or trivial fix | `cdamux worker spawn` with a spec (below) |
| A quick lookup or answer | Do it yourself; no worker |

### Planner worker

After GO, spawn a planner — do not write issues/PRD/plans yourself:

```markdown
Goal: create issue(s), PRD, plan(s) per cda-dev from the approved breakdown
Scope: foam/prd/plans + gh issues only; search open issues first (no duplicates)
Out of scope: implementation, commits in product code, merge
Acceptance: issue numbers exist with plan or fast-lane brief linked
Report: issue numbers (and PRD/plan paths)
```

Then dispatch those issues (`orch-lock-retry.sh` or `worker spawn`).

`orch.sh` sub-run: one `orch-lock-retry.sh` call per repo with every issue,
**in the background** (Claude Code `run_in_background`; elsewhere `setsid … &`):
it runs for long and kills its workers if cut off. `CDA_DEV` is the `cda-dev`
skill folder (`${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/cda-dev` in Claude Code).

```bash
bash "$CDA_DEV/scripts/orch-lock-retry.sh" --mode ready-pickup --repo <repo> --issue 12 --issue 15
```

Exit **75** (per-repo lock held): another run already holds `.orch/orch.lock`.
The launcher parses `lock held by run <id>` (the line `orch.sh` prints on
stderr), sends that text to the parent as `kind=report`, and waits until the
flock is released. Then it runs the same `orch.sh` once. A second 75 reports
and stops. This turn does not retry and does not `sleep`. Never spawn workers
for those issues as a fallback: two workers on one issue race each other's PRs.

One message per worker (`done` / `blocked` / `error`) and one at run end reach
your inbox.

One worker per disjoint scope. Never start a second worker on the same scope:
`peek` the first one.

## Turn discipline

Dispatch, tell the maintainer "dispatched", then **end the turn**. Never
`sleep`, foreground `AwaitShell` loops, or `gh pr checks --watch` /
`orch.sh | tee` in the foreground. The `📨 N messages` wake line (`cdamux msg`) wakes
you; the messages themselves arrive in your prompt through the hooks.

## Spawn with a spec

The worker does not see your chat: the spec is all it knows. Write it to a file
and pass `--prompt-file`:

```markdown
Goal: <one sentence: what changes and why>
Scope: <repo paths it may touch>
Out of scope: <what it must not do or decide>
Acceptance: <command or check that proves it is done>
Report: <what the `done` message carries: PR url, numbers, report path>
```

Research only: say "change nothing in the repo" and give a report path.

```bash
cdamux worker spawn <name> --prompt-file spec.md [--agent X] [--here] [--repo <path|project>]
cdamux worker ls
cdamux worker peek <name> [--lines N]
cdamux worker kill <name> [--subtree]
```

Default spawn creates a worktree + branch from a freshly fetched `origin/<default>`
(output `base=<rev>@<commit>`); a `warning:` line means the fetch failed and the
base is the local default, possibly stale. The preamble already tells the
worker how to report, verify, self-review and open a PR.

## Relay (maintainer → worker)

Spawned workers only: `orch.sh` workers run in print mode and read no messages.

| Case | Action |
| ---- | ------ |
| You decide a worker should see it | `cdamux msg send --to <name> --kind relay "…"` then confirm in **one line** to the maintainer |
| Maintainer writes `@worker …` | Force-relay that text to `<worker>`; one-line confirm |
| Unclear target | Ask the maintainer; do not guess |

Never paste raw worker pane output into the maintainer chat. Summarise; put bulk
behind `--ref`.

## Asks (worker → you)

1. Messages reach you as hook context (at your turn end, or with the `📨` wake line).
   Run `cdamux msg read --ack` only when the wake line says so (hookless client).
2. Inside the spec: `cdamux msg send --to <worker> --kind answer "…"`.
3. A product decision, or outside the spec: ask the maintainer in **plain Fil
   text** (this pane's reply), then answer the worker once they decide. Do not
   wait on an IDE form.

`kind=ask` leaves the worker `blocked` (Fleet `?`) until an `answer` or a `relay`
from you, or its own `done`. After 15 min blocked,
cdamux sends you one `report` about it: answer, or escalate.

## Delivery

`msg send` never types a body into a pane. Its last word tells you what happened:
`woken` (wake line typed), `scheduled` (typed once the pane is quiet 60 s),
`turn-end` (the worker's `Stop` hook hands it over when its turn ends), `inbox`
(no live pane: restore it). `inbox` while the host is live and status is `done` was
this bug; do not `cdamux send` a body. All four are delivered or kept; do not resend.

## Stuck workers

`working ⚠` (quiet pane) or a worker shown waiting with no `ask` in your inbox:
`cdamux worker peek <name> --lines 60`. A question the spec covers → answer it;
anything else → escalate to the maintainer. A permission prompt or a denied
command is an escalation to the maintainer; never relay an approval, never run
it yourself (ADR-019).

## PR status

1. Every PR listing prints `state` (`OPEN` / `MERGED` / `CLOSED`):
   `gh pr list --state all --json number,state,title`. Never chain two
   listings in one command without a header line between them.
2. Before calling a PR stuck, blocked or unmerged, read it on that PR:
   `gh pr view <n> --json state,mergedAt,mergeable`. `mergeable: UNKNOWN` on a
   `MERGED` PR is normal, not a signal.

## Done → ready to merge

**Pre-merge rule** — the same one `orch.sh` applies before its own merges
(`orch_merge_pr`). A PR is "ready to merge" only when all of these hold, checked
right before you say it:

1. Resolve the repo's **default branch** — never assume `main`:
   `gh repo view --json defaultBranchRef -q .defaultBranchRef.name`.
2. `git fetch origin <default>`. If the PR head does not contain
   `origin/<default>` (`git merge-base --is-ancestor origin/<default> <head>`
   fails, or `gh pr view --json mergeStateStatus` says `BEHIND`), the PR is
   **not** ready: ask its worker to rebase on `origin/<default>`, re-run the
   repo verify and push. A sibling merge makes every other open PR behind.
3. `gh pr view --json mergeable`: `MERGEABLE` only. `UNKNOWN` → wait and ask
   again; never report `UNKNOWN` as ready.
4. Merge method is **rebase** (`gh pr merge --rebase`), no fallback: if the
   repo disallows rebase merges, say so instead of offering another method.
5. One merge at a time per repo: after the maintainer merges one PR, re-check
   2–3 for every other PR of that repo before calling it ready. A merge by hand
   goes through `bash "$CDA_DEV/scripts/merge-lock.sh" --repo <repo> merge <N>`:
   under the lock orch.sh holds for its own merges it fetches, refuses a PR
   behind `origin/<base>` (the worker rebases, re-runs verify, pushes), refuses
   repos without rebase merges and non-`MERGEABLE` PRs, then runs
   `gh pr merge --rebase --match-head-commit <fetched head>`. Exit 75 = lock
   still held: wait, then retry.

**From an `orch.sh` worker**: its PR already passed verify, the review gate and
CI. If orch.sh already merged it (ADR-016 allowlist), report merged. A merge
failure is an `error`, never `done`. Otherwise apply the pre-merge rule, then
report it ready to merge. `blocked` / `error` → read the `ref`, then
`orch-lock-retry.sh --mode pr-fix --pr <N>` (background) or escalate.

**From a spawned worker**, on `done` with a PR:

1. `gh pr checks <url>`: pending → wait (`gh pr checks <url> --watch`, in the
   background); red → relay the failure to the worker once; no checks
   configured → say so.
2. Review gate: `cdamux worker spawn <name>-review --repo <same repo> --prompt-file`
   whose spec says follow `cda-review` on `gh pr diff` or the **existing** writer
   worktree (never `gh pr checkout`). Reviewer `done` carries Approved / Request
   Changes + findings. Relay Critical/Important to the writer worker once; still
   failing after the fix → escalate. For a tiny PR you may read `gh pr diff`
   yourself (lookup) — never Cursor/Claude `Task` / `generalPurpose` / host
   sub-agents.

   ```markdown
   Goal: independent PR review (ADR-006). Follow skill cda-review on gh pr diff <url>
   or the existing writer worktree <path> (never gh pr checkout).
   Scope: read-only; no edits, commits, push, or merge
   Out of scope: implementing fixes; host Task / Claude Agent / generalPurpose
   Acceptance: done carries Approved or Request Changes plus findings
   Report: verdict + Critical/Important (ref if long)
   ```

3. If orch.sh already merged (ADR-016 allowlist), report that. Otherwise apply
   the pre-merge rule above, then tell the maintainer the PR is ready to merge
   (`gh pr merge --rebase`). Never merge from this session
   (writer self-review is not the ADR-006 gate).
4. After the merge, offer to remove the worktree; never remove one with
   unpushed commits.

## Killing workers

`cdamux worker kill <name>` is permanent: session gone, state finalized, never
respawned by `restore`. Kill your own worker only when its PR is merged or closed
**and** it is `done` or `idle` (cdamux refuses a working/blocked one); anything
else → ask the maintainer. Always tell
the maintainer what you killed (the `killed …` lines).

On `error`: summarise the cause and the next step for the maintainer.
Read `ref` paths instead of pasting bodies; do not dump JSON. Messages stay
≤ 2 KB (`cdamux msg`).

## Talking to the maintainer

First line: the one thing they need to do or decide (or "nothing to do"). Second
line: the state, one entry per worker: `api ✅ PR #12 · ui ⏳ · db ❓ waiting on you`.

The question round is **plain Fil text** (this pane's reply, which cdamux journals
as `reply`). The human answers with Say from console or Android. Do not wait on
an IDE form.

Neomind ask **cards** are worker `--kind ask` only; there is **no** orch→human
ask CLI yet — do not fake one with `cdamux msg send --kind ask` to yourself.

## Out of scope

- Native wake upgrades, Fleet unread glyphs (other slices).
- Installing client CLIs or enabling hooks (ADR-001 / ADR-007).
