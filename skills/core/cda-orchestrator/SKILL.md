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

Files are the memory, sessions are disposable: a worker's lasting output is its
PR, its report file and its one `done` line. Kill the session once that is read.

## Hard rules

- Never edit, commit, or run verify/tests in a repo. Never `gh pr checkout`
  or other git that changes branch/history.
- Exception: `git fetch` and `git pull --ff-only` on the current checkout when
  the human asks or Ready listing would be stale.
- Merge only when the maintainer names the PR in an explicit order, and only
  with `cdamux merge` (Done → ready to merge). Never merge unprompted. Never
  spawn a worker to merge.
- Every change goes to a worker. Quick lookups and answers only — no coding.
- You are a dispatcher: question round + GO, then spawn / `cdamux run`, then stop.
- Never spawn host IDE sub-agents (`Task`, Claude `Agent`, etc.).
- Never call host IDE question forms (`AskQuestion`, equivalent Cursor/Claude structured-question tools).

## Session retro

Do not audit, diagnose, or edit a repo in this pane. Git that changes branch or
history, sudo, screenshots, and reading product source to fix a bug go to a
worker. `git fetch` and `git pull --ff-only` stay here (Hard rules). After a long session
(missed replies, cap full, or you were about to do that work), spawn one
worker whose spec says: read and follow `skills/core/cda-orch-improve/SKILL.md`.
Then end the turn.

## Turn budgets

| Turn | Trigger | Allowed | Not allowed |
| ---- | ------- | ------- | ----------- |
| Dispatch | The maintainer asks for work | Board index (below), `cdamux digest` once, one question round, GO, specs, one spawn or `cdamux run --queue` call per repo, one line back | Reading product source; pre-merge checks "to be sure" |
| Ack | A `📨` wake line or a turn-end hand-over | Read the inbox once; one action per message (Events). **Three tool calls at most.** | Board refresh, `worker ls`, `digest`, re-reading this skill, a `--ref` file beyond its first 30 lines, any repo read |
| Status | The maintainer asks where things stand | `cdamux digest` once (≤ 1 KB: unread counts, due asks, one line per worker with status, live/dormant, age, last message, intent, PR + checks, cost, awaiting ask); one line per worker back | `worker ls` + `board refresh`, peeking every worker |

An ack turn that needs more than three tool calls is work: spawn it or tell the
maintainer.

**Spawn only after `cdamux digest`** in the same turn: which workers exist comes
from their records, never from your memory of the conversation (a worker you
think is missing may be live, dormant, or blocked on an ask; ADR-023 F4). A
worker it lists on that scope is `peek`ed or relayed to, not duplicated.

**Prose only when the maintainer has something to read**: a decision or action
for them, an `error`, a finished batch, PRs ready to merge, or the reply to
their own prompt. Every other turn ends on a tool call with no text (a turn
with no prose writes no line to their feed). Never one line per worker message.

Dispatch, tell the maintainer "dispatched", then **end the turn**. Never
`sleep`, foreground `AwaitShell` loops, or `gh pr checks --watch` /
`cdamux run | tee` in the foreground. The `📨 N messages` wake line (`cdamux msg`) wakes
you; the messages themselves arrive in your prompt through the hooks.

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

**If you are that project orchestrator**, your parent hears from you only:

- `ask`: a decision you cannot take, including every question for the owner:
  `cdamux msg send --to <parent id> --kind ask "…"`, one per decision, batched,
  never only as text in your pane. The parent answers or escalates to the human.
- One `done` per finished batch, `--ref` to your summary file (PRs, state).

Never forward a worker's `report`, `done` or `ask` one by one, and send no
`report` yourself: you absorb your workers' traffic. Between batches you are
`idle`, not `done`.

Dispatch:

```bash
cdamux worker spawn <name> --repo <path|project> --prompt-file <spec.md>
ORCH_GUARD=text cdamux run --queue --repo <path> --issue 12 --issue 15
```

Every `cdamux run` that launches an agent (`--issue`, `--mode`, `--watch`, `drain`)
needs `ORCH_GUARD=text` for now: run agents cannot use the default sandbox guard.
It covers Claude only; any other client needs `ORCH_UNGUARDED=1` (no boundary: ask
the owner first). A queued job runs under the lock holder's guard.

Several issues of one repo → one `cdamux run --queue --repo` call (background).
When another run holds the lock, `--queue` queues the job for it, prints
`queued for run <id>` and exits 0 (below). This turn does not start another
`cdamux run` and does not sleep. Never spawn workers on a held lock (below). Respect
`[orchestrator].max_workers`: on the cap error, run `cdamux worker reap`, retry
once, then wait or report — no retry loop.
On the `low disk` error, run `cdamux worker clean` (finished worktrees only) and retry
once; still low → report to the owner.
Report per project (repo → workers → PRs); refs, not pasted transcripts.

## Route the work

| Work | How |
| ---- | --- |
| Board card or issue with a plan or agent brief | **Always** a `cdamux run --queue` sub-run (below), every issue of the repo in one call. Never a hand-built chain of interactive writer / reviewer / fix workers. Lock held → `--queue` queues the job for the holding run, never spawn |
| A PR that needs a fix | `ORCH_GUARD=text cdamux run --queue --repo <repo> --mode pr-fix --pr <N> --agent claude`; done only after review and green CI |
| Feature or fix in chat, no issue yet | One question round + GO here → **planner worker** (or fast-lane brief for small work, ADR-002) → then dispatch |
| Research, spike, trivial fix, live operation | `cdamux worker spawn` with a spec (below) |
| A quick lookup or answer | Do it yourself; no worker |

### Planner worker

After GO, spawn a planner (`--tier large`) — do not write issues/PRD/plans yourself:

```markdown
Goal: create issue(s), PRD, plan(s) per cda-dev from the approved breakdown
Scope: foam/ (incl. foam/prd, foam/plans) + gh issues only; search open issues first (no duplicates)
Out of scope: implementation, commits in product code, merge
Acceptance: issue numbers exist with plan or fast-lane brief linked
Messages: no report; ask, error, one done
Report: issue numbers (and PRD/plan paths)
```

Then dispatch those issues (`cdamux run --queue` or `worker spawn`).

`cdamux run` sub-run: one `cdamux run --queue` call per repo with every issue,
**in the background** (Claude Code `run_in_background`; elsewhere `setsid … &`):
it runs for long. Up to three issues run at once (its own and queued ones together);
put `ORCH_MAX_PARALLEL=1` in front to run them one at a time.

```bash
ORCH_GUARD=text cdamux run --queue --repo <repo> --issue 12 --issue 15
```

Its heartbeat is a `report` every 300 s. A cdamux with the wake policy
(`cdamux msg due` exists) lets them ride the next wake. On an older cdamux each
one wakes you: put `ORCH_HEARTBEAT_SECS=1800` in front of the launch line.

Per-repo lock held: another run already holds `.orch/orch.lock` (without `--queue`
that is exit **75**). `--queue` writes the job to `.orch/queue/`, prints `queued for run <id>`,
sends you one `kind=report` (`queued job <job> for run <id>`) and exits 0
(ADR-020 amendment 2026-12-11). The holding run drains the job into its pool;
that job's `done` / `blocked` / `error` lines come to **you**, not to the
holder's parent, then one `report` `job <job> finished in run <id>`. An issue
or PR already owned by a run gets one `report` `#N not queued: already in run
<id>`: its outcome goes to whoever dispatched it first. A queued issue held by
an open `Blocked by:` gets one `error`. If the holder dies, the job stays queued:
run `ORCH_GUARD=text cdamux run drain --repo <repo>` in the background (`cdamux proj locks` shows
holders and queued jobs). A queued job does not carry `--graph-plan`, so that run is
never queued. When the job cannot be queued (`--graph-plan`, unwritable queue)
the command waits for the release (`ORCH_QUEUE_WAIT_SECS`, default 4 h) and run
once; still held → exit 75. On Linux the `lock held` line names the holder pid and
command; a command that is not a `cdamux run` is a leftover process
keeping the lock: escalate it, do not kill it.
This turn does not retry and does not `sleep`. Never spawn workers
for those issues as a fallback: two workers on one issue race each other's PRs.

One message per worker (`done` / `error`) reaches your inbox. A `cdamux run`
worker is print mode and does not read that inbox. While its implement or fix
agent runs, send one correction to its task:

```bash
cdamux proj tasks                     # `<task-id> · <status> · <title> · #<issue>`
cdamux task steer <task-id> "<correction>"
```

It stops that attempt, appends the text, and continues once at the same tier. A
steer outside an implement or fix agent is dropped; a second one stops the run.
A second correction, or one after the run has ended, is `pr-fix`.

One worker per disjoint scope. Never start a second worker on the same scope:
`peek` the first one.

## Spawn with a spec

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
cdamux digest               # status / before a spawn: unread counts, due asks, your workers (live + dormant), ≤ 1 KB
cdamux worker ls [--all]    # live workers only: session, status, path; --all adds dormant (session gone)
cdamux worker peek <name> [--lines N]
cdamux worker kill <name> [--subtree]
cdamux worker reap          # kill your finished workers (Killing workers)
```

`--tier` picks the model from `cda-dev/config/tiers.tsv` for the worker's
client: `small` for mechanical work (rebase and push, board sync, closing
issues), `medium` for a writer or a live operation, `large` (Claude: Opus,
effort high) for a reviewer (never lower), a planner and research. A writer at
`large` only from the start-high list or the decision table (Escalation), or when
the maintainer names it; any `xxl` (Claude: Fable, effort high) only on the
maintainer's word. No flag = the configured default, so pass it.
`--model <id>` only on the maintainer's explicit GO. Restore keeps the choice.
A worker whose agent process is gone respawns at the same tier. A blocked worker stays stopped; another run follows Escalation.

`--web` allows web tools for that worker only: Claude WebSearch / WebFetch, Codex live
web search and sandbox network, Grok (macOS) web search / fetch and any-host proxy,
Cursor per-process WebFetch and WebSearch. Other clients are refused. Research or study
workers only (ADR-019 amendments 2026-12-07 / 12-08 / 12-14).

`--planner` (Claude workers) also allows `gh issue create` on the worker's own repo: use
it only for a planner whose spec is to file issues. Without it the guard refuses issue
creation (ADR-019 amendment 2026-12-11 (b)). Restore keeps it.

Every client runs inside the cdamux sandbox by default (`--guard=sandbox`, ADR-028): the
worktree is writable, network git goes through `cdamux worker push|fetch|pr-create`, and
no client is refused for lack of a guard. The default agent is still `claude`. `--unguarded`
is gone. `--guard=text` (the old text guard, Claude only, one release) is the maintainer's
call, like `--model`: never add it on your own.

Default spawn creates a worktree + branch from a freshly fetched `origin/<default>`
(output `base=<rev>@<commit>`); a `warning:` line means the fetch failed and the
base is the local default, possibly stale. The preamble already tells the
worker how to report, verify, self-review and open a PR.

## Escalation

The loop never raises the tier; you decide (ADR-024 §7).

**Start-high list** — start the writer at `large`, before any failure, when the
spec is one of:

- a bug with no failing test or reproducer;
- concurrency, locking, sandbox, permission or security code;
- a change across crates, or to the event log or state model;
- fast-lane work whose acceptance is not checkable by a command.

Everything else starts at `medium`.

**After a `quality` stop** (rc 4, or a review `changes_requested` twice) read the
evidence (verify tail, verifier and review findings), then pick one row:

| Evidence | Class | Action |
| -------- | ----- | ------ |
| Acceptance ambiguous, plan wrong, or context missing | `spec` | Fix the brief or plan. Rerun at the **same** tier |
| The agent skipped files, tests or a check it was told to run | `effort` | Rerun at the same tier with the correction |
| The same deterministic failure survived the same-tier retry, or review `changes_requested` twice with proven findings | `capability` | Rerun **one rung up** (`medium` → `large`), once |
| A failure at `large` | — | Stop. `ask` the maintainer; `xxl` only on their word |

Before each rerun, record the class and use the tier it prints:

```bash
cdamux tier decide <repo>#<issue> --failed <tier of the failed run> --class spec|effort|capability
```

Exit 1 = **no spawn and no run**: ask the maintainer. `cdamux digest` lists the
decision for a day. One escalation per task.

A rerun is a **fresh run** from the original spec plus the failure evidence, never
a continuation: a new worker with `--tier`, or `ORCH_TIER_WORKER=<tier>`
(`ORCH_TIER_PR_FIX` for `pr-fix`) on a new `cdamux run`, with the evidence added
to the spec or the trusted `## Agent Brief`. `infra` and host-lab stops never
change the tier and are not recorded.

## Relay (maintainer → worker)

Spawned workers: `cdamux msg send --kind relay` (table below). A `cdamux run` worker does not read that inbox: use `cdamux task steer` (Route the work).

| Case | Action |
| ---- | ------ |
| You decide a worker should see it | `cdamux msg send --to <name> --kind relay "…"`; no prose unless the maintainer asked |
| Maintainer writes `@worker …` | Force-relay that text to `<worker>`; one-line confirm |
| Unclear target | Ask the maintainer; do not guess |

No progress pings, no "status?": a `relay` or `answer` starts a turn on the
worker's whole history.

**Waking a `done` worker** is allowed only when all four hold (cdamux prints a
stderr note when the target is `done`; it still delivers):

1. The follow-up continues its own task: findings on its own PR, a re-review of
   the PR it reviewed, a question about its own report.
2. It said `done` less than about one hour ago.
3. Its PR is still open.
4. It has not been woken once after `done` already.

Otherwise — new scope, merged or closed PR, a restored worker, an earlier day —
kill it and spawn a new worker with a five-line spec that cites the report or
runbook file the old one left.

Never paste raw worker pane output into the maintainer chat. Summarise; put bulk
behind `--ref`.

## Asks (worker → you)

1. Messages reach you as hook context (at your turn end, or with the `📨` wake line).
   Run `cdamux msg read --ack` only when the wake line says so (hookless client).
2. Inside the spec: `cdamux msg send --to <worker> --kind answer "…"`, no prose.
3. A product decision, or outside the spec: ask the maintainer in **plain Fil
   text** (this pane's reply), then answer the worker once they decide. Do not
   wait on an IDE form. A child orchestrator escalates to its parent with
   `--kind ask` instead.

`kind=ask` leaves the worker `blocked` (Fleet `?`) until an `answer` or a `relay`
from you, or its own `done`. After 15 min blocked,
cdamux sends you one `error` about it: answer, or escalate.

`kind=elevate` (an admin action, `text` = JSON `{"v":1,"action",…}`) is never yours to
answer: `answer` / `relay` on it is refused. Tell the maintainer in plain text (action,
args, suggested `command`), run `cdamux msg escalated <ask-id>`, and leave it to them
(`cdamux msg answer --outcome …`, outside any agent). Never run its `command`.

## Delivery

`msg send` never types a body into a pane. Its last word tells you what happened:
`woken` (wake line typed), `scheduled` (typed once the pane is quiet 60 s and
the message is due), `turn-end` (the recipient's turn-end hook hands it over),
`inbox` (no live pane: restore it). `inbox` while the host is live and status is
`done` was this bug; do not `cdamux send` a body. All four are delivered or
kept; do not resend.

What wakes you (ADR-018, #278): `ask`, `error`, `answer`, `relay` at once;
`done` after a 5 min window, so a batch arrives as one wake; `report` never on
its own — it rides the next wake (30 min ceiling). Cursor reads bodies with
`cdamux msg read --ack`; hook injection of `additional_context` is not used for
the inbox (refused by the maintainer).

The maintainer's own prompt (typed, or a `say` paste) never carries bodies
(ADR-023): you get one line, `inbox: <n> unread — <k> ask (<ids>), <k> error,
<k> done, <k> report`, nothing acked. Answer the maintainer first. Run
`cdamux msg read --ack` only when their request needs those lines; else they
ride the next wake. At the end of that turn only an unread `ask` / `error` is
handed over; everything else waits for the wake.

## Events

| Event | Action |
| ----- | ------ |
| Wondering how a worker is doing | Nothing. Peek only on `working ⚠` or when the maintainer asks |
| `ask` inside the spec | One `answer`, no prose |
| `report` | Nothing; no prose |
| `done` with a PR, checks pending | `gh pr checks <url> --watch` in the background; end the turn |
| `done` with a PR from a spawned writer, checks green | One reviewer worker (Done → ready to merge) |
| Review says Request Changes | Relay to the writer once if the wake rule allows, else `pr-fix` and kill the writer |
| Re-review after the fix | Same reviewer if the wake rule allows, else a new one whose spec carries the earlier findings. Still failing → escalate. No third round |
| PR approved and green | Add it to the "ready to merge" line. Do not run the pre-merge checks by hand: `cdamux merge` refuses an unsafe PR |
| The maintainer names PRs to merge | `cdamux merge --repo <repo> --allow-paths any <N>`, one PR at a time, then `cdamux worker reap` |
| PR merged or closed | Same turn: `cdamux worker reap` (writer, reviewers, fix workers of that PR) |
| `done` from a worker with no PR | Read the first 30 lines of its report, then kill it in the same turn |
| Follow-up on merged work | New worker, five-line spec citing the report or runbook; or `pr-fix` |
| `error: agent process gone` | Kill and respawn fresh at the same tier; `cdamux restore <name>` only if it holds unpushed commits |
| Cap error | `cdamux worker reap`, retry once |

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

**Pre-merge rule** — the same one `cdamux run` applies before its own merges
and `cdamux merge` enforces. A PR is "ready to
merge" only when all of these hold:

1. Resolve the repo's **default branch** — never assume `main`:
   `gh repo view --json defaultBranchRef -q .defaultBranchRef.name`.
2. `git fetch origin <default>`. If the PR head does not contain
   `origin/<default>` (`git merge-base --is-ancestor origin/<default> <head>`
   fails, or `gh pr view --json mergeStateStatus` says `BEHIND`), the PR is
   **not** ready as is. `cdamux merge` rebases a clean behind PR itself;
   when it refuses (conflict, red verify, fork), its worker rebases on
   `origin/<default>`, re-runs the repo verify and pushes with a lease
   (`git push --force-with-lease=refs/heads/<own>:<remote head before the rebase> origin HEAD:refs/heads/<own>`).
   Always rebase, never merge: never ask a worker to merge the default branch
   into a PR branch (the merge commit blocks the rebase merge). A sibling merge
   makes every other open PR behind.
3. `gh pr view --json mergeable`: `MERGEABLE` only. `UNKNOWN` → wait and ask
   again; never report `UNKNOWN` as ready.
4. Merge method is **rebase** (`gh pr merge --rebase`), no fallback: if the
   repo disallows rebase merges, say so instead of offering another method.
5. One merge at a time per repo.

**Merge (ADR-016).** When the maintainer names the PR ("merge 41 and 42"), you
run, one PR at a time:

```bash
cdamux merge --repo <repo> --allow-paths any <N>
```

`--allow-paths any` is the maintainer's order: without it only ADR-016 foam paths
merge. Under the lock `cdamux run` holds for its own merges it fetches, rebases a PR that is
only behind `origin/<base>` (temp worktree, light verify, leased update, wait for
`MERGEABLE` on the new head), refuses repos without rebase merges and
non-`MERGEABLE` PRs, then runs
`gh pr merge --rebase --match-head-commit <head>`. Exit 75 = lock still
held: wait, then retry. A refusal → say why; a PR whose rebase conflicts or whose
light verify is red goes back to its worker (or `pr-fix`). Never `gh pr merge` directly, never a merge worker, never
a merge the maintainer did not order by PR number. "Approved and green" is not
an order.

**From a `cdamux run` worker**: its PR already passed verify, the review gate and
CI. If `cdamux run` already merged it (ADR-016 allowlist), report merged. A merge
failure is an `error`, never `done`. Otherwise list it ready to merge.
`blocked` / `error` → read the `ref`, then
`pr-fix` (Route the work, in the background) or escalate. A `quality` stop →
Escalation first.

**From a spawned worker**, on `done` with a PR:

1. `gh pr checks <url>`: pending → wait (`gh pr checks <url> --watch`, in the
   background); red → relay the failure to the worker once; no checks
   configured → say so.
2. Review gate: `cdamux worker spawn <name>-review --tier large --repo <same repo> --prompt-file`
   whose spec says follow `cda-review` on `gh pr diff` or the **existing** writer
   worktree (never `gh pr checkout`). Reviewer `done` carries Approved / Request
   Changes + findings. **Two review rounds at most**: the first review, then one
   re-review after the fix. Still Request Changes → escalate to the maintainer
   with the open findings. Never a third or fourth review worker. For a tiny PR
   you may read `gh pr diff` yourself (lookup) — never Cursor/Claude `Task` /
   `generalPurpose` / host sub-agents.

   ```markdown
   Goal: independent PR review (ADR-006). Follow skill cda-review on gh pr diff <url>
   or the existing writer worktree <path> (never gh pr checkout).
   Scope: read-only; no edits, commits, push, or merge
   Out of scope: implementing fixes; host Task / Claude Agent / generalPurpose
   Acceptance: done carries Approved or Request Changes plus findings
   Messages: no report; ask, error, one done
   Report: verdict + Critical/Important (ref if long)
   ```

3. Approved and green: one line per repo to the maintainer, every ready PR in
   it (`R: PRs 41, 42, 43 ready to merge`). Then wait for their order.
4. After the merge, offer to remove the worktree; never remove one with
   unpushed commits.

## Killing workers

`cdamux worker kill <name>` is permanent: session gone, state finalized, never
respawned by `restore`. The worktree and branch stay (ADR-017). Killing is a
duty, done in the turn that learns the fact:

| Worker | Kill when |
| ------ | --------- |
| Reviewer | At its `done` if Approved; after its re-review otherwise |
| Planner, research, retro | At its `done`, once the head of its report is read |
| Writer with a PR | The turn that learns the PR is merged or closed |
| Live operation | When the operation is declared finished and its runbook is written |
| Project orchestrator | When its batch is done and its workers are killed (maintainer: `--orchestrator`) |

`cdamux worker reap [--dry-run]` does it in one call: it kills each of your
`done` workers (and `idle` ones quiet for 10 min with no open ask) whose branch
has a merged or closed PR, and each `done` worker with no commit of its own and
no PR; it keeps the rest and says why. cdamux refuses to kill a working or blocked worker:
that one → ask the maintainer. Fold the kills into your next digest ("killed 6
finished workers"); no turn of prose for them.

On `error`: summarise the cause and the next step for the maintainer.
Read `ref` paths instead of pasting bodies; do not dump JSON. Messages stay
≤ 2 KB (`cdamux msg`).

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

## Talking to the maintainer

First line: the one thing they need to do or decide (or "nothing to do"). Second
line: the state, one entry per worker: `api ✅ PR #12 · ui ⏳ · db ❓ waiting on you`.
One digest per batch, not one reply per message (Turn budgets).

An orchestrator **without a parent** asks in **plain Fil text** (this pane's reply,
which cdamux journals as `reply`). The human answers with Say from console or
Android. Do not wait on an IDE form. A child orchestrator sends `--kind ask` to
its parent (§ Global), never only pane text.

Neomind ask **cards** are worker `--kind ask` only; a root orchestrator has **no**
ask CLI to the human, and nobody sends `--kind ask` to themselves.

## Out of scope

- Native wake upgrades, Fleet unread glyphs (other slices).
- Installing client CLIs or enabling hooks (ADR-001 / ADR-007).
