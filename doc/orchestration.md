# Orchestration — how to run

Skill install path (after `./install.sh`):

```bash
SKILL=~/.cursor/skills/cda-dev   # or Claude / opencode skills dir
```

Host readiness (checks only, never installs):

```bash
./scripts/doctor.sh
```

## Interactive orchestrator (`cdamux orch new`)

`cdamux orch new [--agent X]` starts one long-lived session you chat with; it
follows skill `cda-orchestrator`: it never edits or verifies itself. Chat
requests get one question round + GO, then a planner worker (or fast-lane brief)
before dispatch. Kanban issues go to an `orch-lock-retry.sh` sub-run (it runs
`orch.sh`). On exit 75 the launcher queues the job for the run that holds
`.orch/orch.lock` (see [Lock queue](#lock-queue-exit-75)), prints
`queued for run <id>` and exits 0. Only when the job cannot be queued does it
fall back to: report `lock held by run <id>`, wait until the lock is released,
retry that `orch.sh` once; a second 75 reports and stops.
On Linux the line also names the holder (`holder pid <n>: <command>`), marked
`(not an orch.sh)` when a leftover process, not a run, keeps the lock. Only the
run holds the lock: it unlocks on exit, and its `cdamux` calls and background
loops do not inherit the lock fd (#550).
Never spawn duplicates. A direct
`orch.sh` that finds the lock held still exits 75 at once. Research and small
fixes go to interactive workers; results via `cdamux msg`. After dispatch it ends the turn
and waits for a nudge. The boot prompt is delivered via
`$CDAMUX_HOME/prompts/<host>.md` on the client command line (same path as
workers); the pane exports `CDA_ROLE=orchestrator` next to `CDAMUX_AGENT_ID`.
Requires a `cdamux` with `orch`, `worker`, `msg` (Nix: `cda.aitools.cdamux`).

`cdamux orch new --global` starts (or switches to) the single live
cross-project orchestrator: cwd `$CDAMUX_HOME/global`, agent `scope=global`,
global boot prompt (list projects, pick a repo, dispatch with
`worker spawn --repo` / `orch.sh --repo`). Fleet shows it under
“— global orchestrator”; the spawn modal offers the same via **o** then **g**.

`cdamux orch new --child --path <path|project>` nests a project orchestrator
under the caller’s global session (`$CDAMUX_AGENT_ID` must be `scope=global`):
fresh run, project boot prompt, `parent` = caller, no `scope=global`
(ADR-015 depth ≤ 2). `--path` and `--child` are incompatible with `--global`.

`cdamux orch ls [--json]` lists every recorded orchestrator (global, nested,
stale) with `scope`, `live`, `repo` and `parent`; `cdamux capture <session>`
prints a session's pane text read-only. Details:
[cdamux architecture](../cdamux/docs/architecture.md#read-only-inspection-388).

## Graph orchestration (`cda-graph`)

See **[graph-orchestration.md](graph-orchestration.md)** (cookbook, env vars, graph-plan, cdamux).
Skill: `cda-graph`. ADR: [ADR-005](../foam/decisions/ADR-005-cda-graph-orchestration.md).
Orca comparison: [orca-mapping.md](orca-mapping.md).

## Manual ready-pickup

```bash
bash "$SKILL/scripts/orch.sh" --mode ready-pickup --issue 12 --issue 15
bash "$SKILL/scripts/orch.sh" --mode ready-pickup --issue 12 --dry-run
bash "$SKILL/scripts/orch.sh" --mode pr-fix --pr 88
```

Requires `gh`, an agent CLI, and (for fast-lane) a brief when no
`foam/plans/PLAN-<id>-*` exists: an agent brief comment on the issue, or the foam card itself
(`status: ready` with a `## Acceptance` or `## Done when` section). Only brief comments by an
`OWNER`/`MEMBER`/`COLLABORATOR` count; anyone else's brief is ignored. A foam-only slug
needs no GitHub issue and `orch.sh` makes no `gh issue` call for it.

Each role (`worker`, `reviewer`, `verifier`, `integrator`, `pr-fix`) runs the CLI
resolved as `ORCH_AGENT_<ROLE>` > `ORCH_AGENT` / `--agent` > the CLI of the session
that launched `orch.sh` > first CLI on `PATH`
([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)). `--dry-run`
prints the worker's `client: <cli> (<source>)` line, source being
`flag`, `role-override`, `override`, `parent` or `path`:

```bash
ORCH_AGENT_WORKER=codex bash "$SKILL/scripts/orch.sh" --mode ready-pickup --issue 12 --dry-run
```

Each role also runs at a **tier** (`small`, `medium`, `large`, `xxl`; `integrator`
defaults to `small`, `planner` and `research` to `large`, the writer and `pr-fix`
to `medium`; the reviewer is never below `large` and ignores `ORCH_TIER`; the
verifier is never below the writer's tier), turned into CLI flags by
[`config/tiers.tsv`](../skills/core/cda-dev/config/tiers.tsv) — e.g. `claude` at
`medium` runs `claude -p --model sonnet --effort medium`, `large` is
`opus --effort high`, and `xxl` is `fable --effort high`. `ORCH_TIER_<ROLE>` and
`ORCH_TIERS_FILE` change it ([configuration](configuration.md)); an agent command that
already passes `--model` / `-m` is `pinned`. `--dry-run` adds a
`tier:` line for the worker, then `tier[reviewer]:` and `tier[verifier]:`. When that CLI is `grok`, the flags
also include `--background-wait-timeout` (`ORCH_GROK_BG_WAIT`, default 3600) so a
background verify longer than grok's 600 s default does not kill the worker.

The `claude` rows name **aliases**, so Claude Code picks the model version:

| Alias | Model | Claude Code |
|-------|-------|-------------|
| `opus` | Opus 5.6 (`claude-opus-5-6`) | 2.1.354 or later |
| `sonnet` | Sonnet 5.6 (`claude-sonnet-5-6`) | 2.1.354 or later |
| `fable` | Fable 5.2 (`claude-fable-5-2`) | 2.1.321 or later |

An older CLI resolves an alias to an earlier model: run `claude update`, or update
the package that provides `claude` (this repo does not pin it). In Claude apps
gateway sessions the gateway sets `opus` and `sonnet`, and `fable` is Fable 5.
`ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL` and
`ANTHROPIC_DEFAULT_FABLE_MODEL` override an alias. Source:
[Claude Code model configuration](https://code.claude.com/docs/en/model-config).

`cdamux run` checks what an alias resolved to against this table, from the
`model` of the CLI's `system/init` event, and warns on a mismatch (it does not
refuse; an `ANTHROPIC_DEFAULT_*_MODEL` override or a gateway model warns too):

- `--dry-run` starts a one-turn `claude -p` for the worker's alias, stops it at
  that event and prints `model: <id>` or `model mismatch: …` (it may cost one
  small request). The CLI starts in `/`, so the repository's own settings are not
  read, and never from a worker or run agent session (`CDAMUX_AGENT_ID` of a
  worker, or `CDAMUX_AGENT_RUN`, set on every agent `cdamux run` launches),
  which may run `--dry-run` but must not start a process through it.
- A real run reads the event of its own stream, warns when the agent call ends
  and records the id as `resolved_model` on the run's `usage` event (a call
  stopped before its result has none).

Interactive spawns (`worker spawn`, `orch new`) are not checked; their `usage`
events carry the model of the transcript.

**Failures** ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)): the loop
does not raise the tier. An agent crash stops at once (`infra: …`, rc 4). A red
verify or a failed grounding check retries once at the same tier and model, with
the effort one step up where the tier row names one, then stops
(`quality: …; parent decides the next tier`, rc 4). The parent picks the next
run's tier by ADR-024 §7 (`cdamux tier decide`); `xxl` only on the maintainer's
word. A `graph implement` or `graph fix` phase with no new worker-log or
pane bytes and no file edited in the worktree for `ORCH_SILENT_GRAPH_SECS` (default 900) is `blocked` with one parent
`kind=report` and does not start another fix hop. Worker Agents and graph nodes
under `$CDAMUX_HOME` show the tier of the latest run.

**Steering a live run:** the parent writes the correction text to
`<repo>/.orch/run/<worker-id>.steer` (`<worker-id>` is the issue number; a pr-fix
run uses `.orch/run/pr-<n>.steer`, and the ship-fix hops of an issue run honour the
same file as the issue's implement and fix hops). While an
implement or fix agent runs, the loop consumes the file, stops that attempt, appends
the text to the prompt as a `## Correction` block and reruns at the same tier. A
steer does not use an iteration and is allowed once per run; a second one blocks
(`steered twice; parent decides`, rc 4). Write the text to a temp file in the same
directory and `mv` it to `<worker-id>.steer`, so the loop never reads half a message.
A file written while verify, the grounding check or the review gate runs stays on disk:
if verify fails, the next fix attempt in the same loop consumes it; if the run ends
first, it is removed when the next loop for that worker id starts.

Print-mode `orch.sh` with `CDAMUX_AGENT_ID` set sends the parent one more
`kind=report` every `ORCH_HEARTBEAT_SECS` (default 300). The line names three
fields: `phase` (latest worker progress phase, including `blocked`), `age`
(seconds since the timer was armed), and `issues` (the issue ids of this
invocation). The first report waits one interval, so a run that finishes
sooner sends only the usual run-end message. No parent id sends nothing.
Heartbeats do not replace the per-worker terminal message or the run-end
message. A `report` never wakes the parent on its own (cdamux wake policy,
ADR-018 amendment 2026-12-07): heartbeats ride the next wake or prompt, with a
30 min ceiling. On a cdamux without `cdamux msg due`, each one starts a parent
turn: set `ORCH_HEARTBEAT_SECS=1800` there.

`pr-fix` only works on same-repo PRs: a cross-repository (fork) PR, a PR whose
head branch is the default branch, or unreadable PR metadata ends `blocked`
before any agent run (and before the PR is checked out).

`pr-fix` also acts on **review feedback**. `orch.sh` fetches, with `gh`, the latest
`CHANGES_REQUESTED` review per author, unresolved review threads (first 100) and
conversation comments newer than the head commit, keeps only `OWNER`/`MEMBER`/`COLLABORATOR`
authors, and appends them, quoted, to the prompt as `## Review feedback`; the agent never
fetches PR text itself. After fixing, the worker posts one summary comment (starting with
`<!-- orch:pr-fix-summary -->`, which `orch` ignores) mapping each item to its commit or the
reason it was not addressed; it never resolves threads. An item that conflicts with the plan,
an ADR or a product decision ends `blocked`. A failed feedback lookup ends `blocked`; no
trusted feedback and green checks (or no checks with `allow-no-checks`) ends `done: PR N
nothing to fix` with no agent run and no checkout.

Per issue the harness runs: worker loop (agent → verify, retry prompt carries
the failed verify output or verifier findings) → PR exists → **independent review** (fresh
`reviewer.md` agent at tier `large`, verdict read from a file in a `mktemp -d` dir
outside the worktree and `.orch/`, never from stdout;
`changes_requested` gives the worker one fix iteration, then re-review once, then
`blocked`; a verdict `error`, no verdict or a failed reviewer blocks at once with
`review: error`, no fix iteration) → CI green + `MERGEABLE` → `done`. `pr-fix` runs the same review gate.

Ready-pickup fetches the repo's default branch (resolved from `origin`, never
assumed `main`) and cuts every worktree from `origin/<default>`, so a plan merged
upstream is found even when the local checkout is stale. An agent that exits
non-zero fails its iteration (no verify on an untouched tree). An ADR-016 merge
holds `.orch/merge.lock` (sibling workers merge one at a time), fetches again,
rebases + re-runs verify-gate + pushes when the branch is behind, refuses
`mergeable=UNKNOWN`, and merges with `gh pr merge --rebase` only; a repo that
disallows rebase merges, or any failed step, ends the issue `error`. The lock is
`flock(2)` (flock(1), else a perl helper on stock macOS), so a dead holder never
leaves it stale; merges by hand use `skills/core/cda-dev/scripts/merge-lock.sh --repo <repo> merge <N>`
(same lock, fetch, `--rebase --match-head-commit`). A PR that is only behind
`origin/<default>` is rebased by the script itself: temp worktree on the PR head,
`git rebase`, a light verify (verify-slice, `ORCH_MERGE_REBASE_VERIFY` overrides,
a docs-only diff skips it, except that a meta merge runs a declared `verify-gate` or `verify:`
command), a leased update of the PR branch, a bounded wait
(`ORCH_MERGE_REBASE_WAIT`) for GitHub to show the new head, a CI watch on that head
(green only; no checks need `ORCH_ALLOW_NO_CHECKS=1`), `MERGEABLE`, then
the merge pinned to that head; the temp worktree is always removed, also on
INT/TERM. A conflict (or another rebase failure), a red verify, red or missing CI,
a fork PR or no write access is refused. The maintainer
runs it, or names the PR and the cdamux orchestrator runs it (ADR-016 amendment
2026-12-07): never a worker spawned to merge, never a merge nobody ordered. After that
merge succeeds and the lock is released, `orch_board_reconcile` runs once
(`cdamux merge`: `cdamux board reconcile --pr`)
(`ORCH_BOARD_RECONCILE=0` or a repo without `foam/board` skips it). A reconcile
failure does not change the merge exit status. `merge-lock.sh -- CMD` only holds
the lock. Every `gh` call of
the merge path runs in the worktree (or `--repo`), never an inherited `GH_REPO`.

**`cdamux merge`** ([PLAN-680](../foam/archive/plans/PLAN-680-cdamux-merge-locks-queue.md) slice 3,
[ADR-032](../foam/decisions/ADR-032-cdamux-merge-locks-queue.md)) is `merge-lock.sh merge`
and the ADR-016 meta gate in Rust; `merge-lock.sh` is now a shim over it.
`cdamux merge <repo> <n>` (or `--repo R <n>`, repo defaults to the current directory;
a linked worktree resolves to its main checkout) takes `.orch/merge.lock`, then applies
the rules above with the same exit codes (0 merged, 1 refused, 2 usage, 75 lock held after
`ORCH_MERGE_LOCK_WAIT`) and the same refusal text,
`merge-lock: PR #N not merged: <reason>`. It also refuses unless the PR files (`gh pr diff`,
a rename's old path included) **and** the diff of the fetched head are inside the ADR-016
allowlist (`foam/**` except `foam/features/**`, `prd/`, `plans/`), before anything is
rebased. `--allow-paths any` lifts that gate for a maintainer merging a code PR by hand
(`merge-lock.sh merge` has no gate); `--no-rebase` refuses a PR behind `origin/<base>`
instead of rebasing it. After the leased push the head poll (`ORCH_MERGE_REBASE_WAIT`,
step `ORCH_MERGE_REBASE_POLL`, default 1 s) waits for the pushed sha and refuses at once
when GitHub shows a third one. CI is watched on the rebased head only, as in bash; a PR
that is not behind is merged on `MERGEABLE`. In that default (meta) mode it also reads the
review verdict ([ADR-033](../foam/decisions/ADR-033-cdamux-run-parity-shim.md) decision 6,
[#757](https://github.com/chatondearu/ai-dev-kit/issues/757)): the latest `review.verdict` event
of the PR (`repo`, `data.pr`) must be `approved` or `skipped` **and** carry the fetched head sha.
`changes_requested`, `error`, no verdict and a verdict of another sha (a push or a rebase since)
all refuse, exit 1: `review verdict of PR #N is <verdict>`, `... is stale (judged <sha>, head is
<sha>)`, `no review verdict for PR #N`. The check runs after the allowlist and before any rebase;
the rebase `cdamux merge` does itself is verified and CI-watched under the lock, so a PR that was
only behind still merges on the verdict of its old head. `--allow-paths any` is the maintainer's
hand merge and reads no verdict.
`cdamux merge --repo R -- CMD...` runs CMD in the repo under the lock and exits with its
status. After a merge, and after the lock is released, one `cdamux board reconcile --pr`
runs (a failure stays exit 0; refusals, a held lock and `-- CMD` do not reconcile).

**`cdamux board reconcile`** ([PLAN-681](../foam/plans/PLAN-681-orch-parity-shim.md) slice 10,
[#759](https://github.com/chatondearu/ai-dev-kit/issues/759)) is `foam-board.sh reconcile`
in Rust, with the drift rule of the live board: an `in-progress|in-review` card whose PR
merged into the default branch on or after its `updated` day (head `feat/<id>-issue-<id>`, or
the PR closes the card's `github_issue`). No flag reports (`drift<TAB>card<TAB>status<TAB>PR #n`),
`--write` marks the cards `done` in the work tree, `--pr` takes the merge lock, cuts a temp
worktree of `origin/<default>`, makes **one commit**, opens a `board/reconcile-*` PR, merges it
when its checks are green and closes the cards' issues. Checks not green: the PR stays open and
the next run lands it (a stale one, behind the default branch, is closed). Once the cards are
`done` there is no drift, so a second run is a no-op.

Every mode also prints `unblocked<TAB>card<TAB>…` for each `backlog` card with `## Goal` and
`## Acceptance` (or `## Done when`) whose `blocked_by`, not empty, is all done, a card this run
moves to `done` included, shown as `(drift)`
([#1037](https://github.com/chatondearu/ai-dev-kit/issues/1037)). A blocker with no card file
counts as done when it is a closed GitHub issue. `--pr` prints no such line when the open
reconcile PR holds more than a reconcile and is left for the maintainer. It is a report only: a
human moves the card to `ready`.

The same commit archives finished plans ([#766](https://github.com/chatondearu/ai-dev-kit/issues/766)):
when every card a plan names (`**GitHub**` line, `Issue` column of `## Slices`) is `done`, it moves
to `foam/archive/plans/`, its PRD to `foam/archive/prd/` with the last plan naming it, and links in
tracked Markdown follow. `--dry-run` lists drift and moves; `--no-archive` skips the moves. The
commit is refused unless it holds only card `status`/`updated` lines, those moves and link paths.
Card format, `ORCH_*` names and the `.steer`
path are unchanged; `.orch/run` keeps the worker logs and `.steer` files only: worker phase,
message, agent (`cli|model|effort|tier`) and phase history come from the `tasks` projection
(`cdamux proj tasks`, `cdamux proj progress`).
Events (fail-open): `pr{action: merge|update|checks|mergeable|allowlist|verdict, number, head,
allowlist}` (`verdict` = the review check: `ok`, and the `state` it found) (the successful `merge` carries the idempotency key `pr.merge:<repo>#<n>:<sha>`)
and `lock{name: merge, action: acquire|wait|refuse|release}`.

**`cdamux pr watch`** ([PLAN-681](../foam/plans/PLAN-681-orch-parity-shim.md) slice 5,
[#754](https://github.com/chatondearu/ai-dev-kit/issues/754)) is `orch_pr_checks_watch`,
`orch_pr_mergeable` and the merged check of `lib/ci.sh` in Rust, with the same env names and
timings. `cdamux pr watch <repo> <n>` (or `--repo R <n>`; `--timeout S` overrides
`ORCH_CI_TIMEOUT`, `0` is one look) polls CI every `ORCH_CI_POLL` (5 s) up to
`ORCH_CI_TIMEOUT` (1800 s), keeps "no checks reported" pending for `ORCH_CI_NO_CHECKS_GRACE`
(60 s) so a fresh push can register its checks, then on green asks the mergeable state
(UNKNOWN re-asked up to `ORCH_MERGEABLE_WAIT`, 60 s). It prints one word on stdout: `green`,
`red`, `none` (no checks; green only with `ORCH_ALLOW_NO_CHECKS=1` or `orch: allow-no-checks`
in the checkout's AGENTS.md), `timeout` (not a red CI), `merged` or `closed`. A PR merged by
the maintainer during the watch ends it as done (exit 0), a failed lookup never counts as
merged. Exit 0 for `green` on an OPEN, MERGEABLE PR or `merged`, 1 otherwise, 2 usage.
Events (fail-open): `pr{action: checks|mergeable|state, number, head}`, one per transition,
each with the idempotency key `pr.<action>:<repo>#<n>:<head>:<state>`, so a re-run of the
same head appends nothing. `cdamux_core::pr_watch::wait_head` is the shared `headRefOid` poll
(waits for the pushed sha, refuses on a third sha and at the bound, which starts at the call,
right after the leased push; `ORCH_MERGE_REBASE_WAIT` / `ORCH_MERGE_REBASE_POLL`); `cdamux
merge` still carries its own copy until [#757](https://github.com/chatondearu/ai-dev-kit/issues/757)
swaps it for the helper.

Before each graph iteration, before PR lookup, and before each review round it
checks the branch PR state (`gh pr list --state all`): **MERGED** → `done`
(`merged by maintainer`), no further pushes. Lookup accepts OPEN or MERGED.
If the loop is green but no PR exists, one bounded agent step asks to commit,
push, and open a PR with `Closes #N`, then re-looks up; still none → `blocked`.
Worktrees are kept at run end; `--force-clean` removes the one of a `done` run.
See [ADR-006](../foam/decisions/ADR-006-review-gate-fail-closed-verify.md).

**Verify levels.** `orch_resolve_verify <dir> [role]` picks the command for
`worker` (every iteration), `pr` (once that command is green, before the loop
returns and a PR is opened), or `gate` (once on the orchestrator after the
last green worker loop, including a review-fix loop). The role
reads `verify-slice:`, `verify-pr:` or `verify-gate:` in `AGENTS.md`, then the
same key in `.cda/verify.toml` (`slice`, `pr`, `gate`, or the `verify-*`
names). An `AGENTS.md` line wins over the toml file. A role with no level
keeps the legacy command: the fenced block under a `Verify` heading, then a
`verify:` line, then the repo heuristics
([ADR-006](../foam/decisions/ADR-006-review-gate-fail-closed-verify.md)).
One level never fills in for another, so a worker does not run `verify-gate`
and that command is not written to the worker log (`.orch/verify.log`).
When `verify-gate` is declared and `ORCH_VERIFY` is unset, ready-pickup runs
it once after review approves, including when the branch already contains
`origin/<default>` and when the ADR-016 merge is skipped. Output goes to
`.orch/gate-verify.log`. A behind-rebase runs it again, because the tree
changed. Under `ORCH_VERIFY_TRUST=untrusted` (pr-fix), a level the allowlist
rejects is skipped when the legacy command is allowlisted (`bash scripts/check.sh`
and `bash scripts/verify.sh` are both fixed paths on that list). A leading
`heavy` or `heavy:` is not part of that check: when the command under the
marker is allowlisted, pr-fix keeps the marked line so the step still takes
a slot.
`ORCH_VERIFY` overrides every role. `--dry-run` prints `verify: verify[worker]:`,
`verify: verify[pr]:` and `verify: verify[gate]:`.

**`cdamux verify`** ([PLAN-679](../foam/archive/plans/PLAN-679-cdamux-run-core.md) slice 1)
is the same resolution, allowlist and failure classes in Rust; `lib/verify.sh` stays
the shipping engine. `cdamux verify --level slice|pr|gate [--repo DIR] [--trust untrusted]
[--log FILE]` resolves the command, runs it under `bash -euo pipefail -c` in the repo,
copies its output to `--log` (default `$CDAMUX_HOME/verify/<level>-<ms>.log`) and exits
with its code. A refusal (no command, an empty `heavy` marker, a command outside the
allowlist when untrusted) exits 1 and runs nothing. `ORCH_VERIFY_TRUST=untrusted` is read
when `--trust` is not given. `--print` prints the three `verify[...]:` lines.
`cdamux verify retry-prompt --prompt P --wt W --log L [--verifier]` writes
`<W>/.orch/worker-prompt-retry.md` as `orch_verify_retry_prompt` (`--verifier`:
`orch_verifier_retry_prompt`) and prints its path.

**`cdamux run --repo R --issue N [--agent CMD] [--dry-run]`** ([PLAN-679](../foam/archive/plans/PLAN-679-cdamux-run-core.md)
slices 5a and 5b, [PLAN-681](../foam/plans/PLAN-681-orch-parity-shim.md) slice 8) runs one issue
from a worktree to a pull request and then ships it: implement, verify, fix, open the PR, grounding
verifier, review by diff class, CI watch and, for a meta PR only, `cdamux merge` (step 5 below).
A code PR ends `in-review`. `orch.sh` is a flag-mapping shim over it (see **`orch.sh` shim** below).

`--dry-run` prints the branch (`feat/<N>-issue-<N>`), the worktree
(`<R>/.orch/worktrees/<N>-issue-<N>`), the run context (PRD under `foam/prd/`, epic from the
issue's `## Parent` / `Part of #N`, ADR list), `max_iter`, the worker client and tier, the
`verify print` lines, and the spec (`spec_ref`, `lane`). It spawns nothing and writes nothing.
The module `cdamux-core::run_prep` carries the same rules as `orch_worktree_add` /
`orch_worktree_bootstrap` / `orch_disk_guard` and `orch_resolve_context` / `orch_render_prompt`.

The real run (`cdamux-core::run_issue`, host `run_issue_host`) does, in order:

1. `run.start` (`mode: run`, `issues`) and `task.create` (`kind: issue`, `github_issue`, `run`),
   then `task.update` `running`; the run id is `ORCH_RUN_ID` or a new `r-…`, exported so the
   `verify.*` and `agent.exit` events carry it.
2. Worktree and branch from `origin/<default>` (fetched once, best effort), the spec of
   `cdamux task pick` (written to `.orch/`), the run context and `prompts/worker.md` rendered to
   `.orch/worker-prompt.md` (`ORCH_WORKER_PROMPT` overrides the template).
3. The loop of `run_loop` (`ORCH_MAX_ITER`, default 10): per hop `agent.spawn` (phase `implement`,
   then `fix` with the retry prompt of the failed verify log), slice verify (`verify.start/end`; then
   the `pr` level when declared and `ORCH_VERIFY` is unset), `agent.exit`, and `task.update` with
   the phase. Before each hop the PR of the branch is looked up: MERGED ends the run `done: merged
   by maintainer` (the OPEN PR of the branch, else a MERGED one whose head is the worktree head, once the run
   committed: a merged PR of an earlier run never ends a rerun). Exit codes are the loop's: 0 done, 1 cap reached, 4 infra or a second product
   miss or a second steer, 5 host lab, 6 silent (see below).
4. A green loop with no PR gets one bounded agent step (`.orch/open-pr-prompt.md`): commit, then
   `git push origin HEAD:refs/heads/<branch>` and `gh pr create --body-file .orch/pr-body.md`, the
   forms the text guard accepts (ADR-019; the run itself never pushes). No PR afterwards is
   `blocked: no PR for branch …`, rc 1.

   The prompts name the kit's `foam-board.sh` by absolute path, found through the `cda-kanban` skill
   link in the Claude config dir (the same path the guard is given). Without it a run of issues is
   refused before it starts; with `ORCH_UNGUARDED=1`, any copy `run --watch` would use also counts.
5. The ship pipeline (`cdamux-core::run_ship`, [ADR-033](../foam/decisions/ADR-033-cdamux-run-parity-shim.md)
   decision 6), on an OPEN PR, in this order; each stop is `blocked`, rc 1 unless noted:
   - **Grounding verifier** (`ORCH_GRAPH_VERIFY`, default on): one pass of `prompts/verifier.md`
     (`ORCH_VERIFIER_PROMPT`). A failure gets one fix hop and one re-check, then rc 4 `quality:
     grounding verifier failed`; a missing template is rc 5.
   - **Review gate** (`run_review::gate`): a `kind=review` child task and a `review.verdict` event
     carrying the PR head sha and the PR number. At most `ORCH_REVIEW_MIN_LINES` (default 50) changed
     lines and no risk path (`ORCH_REVIEW_RISK_PATHS`: `cdamux/crates`, `scripts`, `.github`, `hooks`) is
     `skipped` with its class as reason; otherwise a fresh reviewer (`prompts/reviewer.md`,
     `ORCH_REVIEWER_PROMPT`, `ORCH_AGENT_REVIEWER`) reads the head in a throwaway worktree and writes a
     verdict file outside it. `changes_requested` gets one fix hop (the agent pushes with
     the same `git push` line; the run waits for GitHub to show the new head) and one re-review, then
     `blocked: review: changes_requested`. A missing or unreadable verdict, a crashed reviewer or a
     head that moved while it ran is `error`: blocked at once, no fix hop. A review outcome is not an
     ADR-024 failure class.
   - **Gate**: a declared `verify-gate` then runs in the worktree (log `.orch/gate-verify.log`); a
     failure blocks. Without that line, or with `ORCH_VERIFY` set, this step is skipped.
   - **CI watch** (`pr_watch`): red, no checks (without `orch: allow-no-checks`), a timeout
     (`ORCH_CI_TIMEOUT`) and a PR that is not `MERGEABLE` each block. A PR the maintainer merged during
     the watch ends the run `done: merged by maintainer`.
   - **Meta merge**: only when every PR file is inside the ADR-016 allowlist, `cdamux merge` (default
     mode, under `.orch/merge.lock`, verdict check included) runs in process: `done: PR #N merged
     (ADR-016 allowlist)`. Any other PR ends `done: PR #N checks green, in-review ...` and is the
     maintainer's to merge; a refused merge is `blocked`.
6. `task.update` (`done` or `blocked`, `pr`), `run.end` (`ok` or `blocked`), and one notice to the
   parent: `kind=done`, or `kind=error` when blocked (ADR-031 §9).

With `CDAMUX_AGENT_ID` set (the parent) the run also sends a `kind=report` every
`ORCH_HEARTBEAT_SECS` (default 300, a positive number) reading `heartbeat phase=<phase> age=<n>s
issues=<N>`; the first one waits a full period and the timer stops before the end notice. No parent,
no heartbeat. The agent is `--agent`, else `ORCH_AGENT_WORKER` / `ORCH_AGENT`, else the parent's
client, else the first CLI on `PATH`; it runs through `launch::launch` (tier, boundary, trust
preflight; `ORCH_GUARD=text|sandbox`, `ORCH_UNGUARDED=1`). Today every run, queue and watch
command below needs `ORCH_GUARD=text` (Claude only): the default `sandbox` is refused for run
agents ([run.md](../cdamux/docs/run.md#agents-of-a-run)).

The failure class of the loop (slice 6, `cdamux-core::run_loop`, ADR-024 §2) ports
`orch_graph_worker` and `orch_loop_failure_kind`. Every agent end appends `agent.exit` with
`rc` and `class` (`ok|infra|quality|steered|silent|killed`; the last three belong to the
steer and watchdog slices). A non-zero exit without `.orch/agent-ok` is `infra`: the loop
stops at once, reason `infra: agent exited <rc>` (`infra: agent did not start: <why>` when the
launch was refused), rc 4, no retry. A `product` verify failure
gets one retry at the same tier, then stops with `quality: ...; parent decides the next
tier`, rc 4. A `hostlab` verify failure is blocked, rc 5, no fix hop. The loop never raises
the tier. `cdamux run --issue` and `--mode pr-fix` both use it.

**`cdamux run --repo R --mode pr-fix --pr N --agent CMD`** ([PLAN-681](../foam/plans/PLAN-681-orch-parity-shim.md)
slice 6, `cdamux-core::run_pr_fix`, row 22 of the audit) ports `orch.sh --mode pr-fix`. Before any
checkout it refuses, exit 1, with the bash text on stderr: unreadable metadata, a merged or closed
PR (`blocked: PR N is merged; nothing to fix`), a fork, a head on the default branch, a head ref
that is not a plain branch name. The feedback is only the OWNER/MEMBER/COLLABORATOR text, quoted
line by line and appended to the prompt after rendering, so it is data and never a placeholder or a
heading: the latest `CHANGES_REQUESTED` review per author, unresolved review threads, and comments
newer than the head commit (not the `<!-- orch:pr-fix-summary -->` summaries). Unreadable feedback
is blocked; no feedback and green checks is `done: PR N nothing to fix (...)` without a worktree. The
worktree `<R>/.orch/worktrees/pr-N-fix` must sit on the PR head commit (else `head diverged`). When
another worktree holds the PR head branch (an issue run keeps its own), the run is blocked before
creating one and names it (#1034). A leftover `pr-N-fix` on another branch is removed first, unless
it holds uncommitted files or a detached HEAD. The loop
above runs the agent (`--agent` or `ORCH_AGENT`, launched in the worktree like an issue run's:
today `ORCH_GUARD=text`, see [run.md](../cdamux/docs/run.md#agents-of-a-run)) and an untrusted verify (the #720 allowlist; an AGENTS.md verify block with comment
lines resolves). Then, through the worker helpers (hardened git pinned to the git dirs recorded
before the agent ran), it checks that `origin/<head>` did not move, pushes, and posts
`.orch/pr-fix-summary.md` (read without following links, sent on stdin to `gh pr comment
--body-file -`, marker added when missing, skipped when the agent already posted it). Then the review
gate of step 5 (tiered by diff class, one fix hop, logs in `<R>/.orch/run/pr-N-review-<round>.log`),
the CI watch and the `MERGEABLE` check; `done` only when all three pass. The run has no merge step.
The agent is resolved before the lock (`--agent`, `ORCH_AGENT_PR_FIX`, `ORCH_AGENT`, the parent's
client, `PATH`); `--dry-run` prints `pr-fix pr=N dry=1` and the verify lines.

**`cdamux task pick <id>... [--repo R] [--wt W] [--base REF] [--check]`** ([PLAN-681](../foam/plans/PLAN-681-orch-parity-shim.md)
slice 4, the Rust side of #664) resolves the spec of each issue number or card slug once.
Precedence: a `foam/plans/PLAN-<id>-*.md` or a plan linked from the card (`[[../plans/PLAN-051-x]]`,
whatever its number), then the latest `## Agent Brief` comment of an OWNER/MEMBER/COLLABORATOR
(numeric ids only), then a `ready` card with `## Acceptance` or `## Done when`. Card text is read
from `--base` (default `HEAD`), never from the working tree (ADR-006). It prints `spec_ref`
(the plan path, or `.orch/brief.md`), `lane` (`full` for a plan, else `fast`) and `source`; with
`--wt` it also writes `<W>/.orch/brief.md` and `<W>/.orch/spec.json`. `--check` writes nothing and
lists, per id, each missing piece with its fix; exit 1 when any id has no spec. `cdamux run
--dry-run` prints the same `spec_ref` and `lane`, and exits 1 with the missing pieces when there
is none.

**`orch.sh` shim** ([ADR-033](../foam/decisions/ADR-033-cdamux-run-parity-shim.md) decision 8, #950): the
script maps its flags to `cdamux` and `exec`s it, so the exit code is `cdamux`'s. `cdamux` comes from
`$CDAMUX_BIN`, else `PATH`; without it the shim exits 2. It stays one release.

| `orch.sh` | `cdamux` |
| --------- | -------- |
| `--mode ready-pickup --issue N…` | `run --issue N…` |
| `--mode pr-fix --pr N\|URL` | `run --mode pr-fix --pr N` |
| `--mode drain` | `run drain`; `--help` shows its help, `--dry-run` starts nothing (exit 0), other flags are refused (exit 2), except the dropped ones and `--max-parallel`/`--max-iter`, which set the env |
| `--gate-batch PR…` | `run gate-batch PR…` |
| `--mode intake` | prints that intake is skill-driven, exit 0 |
| `--graph-plan F`, `--agent`, `--fail-fast`, `--force-clean`, `--dry-run`, `--repo` | same flag |
| `--max-parallel N`, `--max-iter N` | `ORCH_MAX_PARALLEL`, `ORCH_MAX_ITER` |
| `--no-progress`, `--no-graph` | accepted and dropped |
| `--sandbox` | refused by `cdamux` (exit 2) |

`ready-pickup --dry-run` exits 1 when an issue has no spec. A shim whose `cdamux` is missing or too
old (`cdamux help run`) exits 2.

Not carried over: the bash SIGINT/SIGTERM trap, the `orch.sh --help` text (use `cdamux run --help`),
removing the worktrees of `done` issues at run end (kept unless `--force-clean` or
`ORCH_FORCE_CLEAN=1`; `cdamux run cleanup` removes them), board reconcile at run start and end (only
`cdamux merge` runs it, else `cdamux board reconcile`), and the integrator agent.

**Steer** ([PLAN-679](../foam/archive/plans/PLAN-679-cdamux-run-core.md) slice 7; supersedes ADR-024 §6):
`cdamux task steer <task> "text"` appends `task.steer`. The module `cdamux-core::run_steer` is what
the loop calls: `take_at` consumes the oldest pending steer of the task while an implement or fix
agent runs and appends `task.steer.ack` (`steer`, `consumed_by`, `idem` per steer, so a retried
read consumes nothing twice); `drop_pending_at` marks steers written outside that window
`consumed_by: dropped`. `SteerBudget` relaunches once at the same tier with a `## Correction`
section (≤ 2 KB) and stops the run on the second steer (`steered twice; parent decides`, rc 4);
`agent.exit.class` is `steered`, loop rc 7. `shim_scan` turns a new `.orch/run/<wid>.steer` file
into one `task.steer` event (`via: file`) and removes it. `cdamux run --issue` polls steers and the
silence watchdog while the agent runs: `launch::launch_watched` starts the print-mode agent as a
child writing to `.orch/agent-<phase>-<iter>.log` and `watchdog::watch_agent` watches it. A steer
stops the agent and relaunches it with the correction (not an iteration; `agent.exit` class
`steered`); the second steer ends the run (rc 4, no verify). Silence stops the agent tree at the
`[run.watchdog]` bound: class `silent`, rc 6, no verify, no next hop. The open-PR step is watched
with the fix bound. A steer outside an implement/fix hop is dropped. The same rule (one relaunch,
rc 4 on the second) holds for the agent of `cdamux run --mode pr-fix` (task `pr-fix <n>`, file
`.orch/run/pr-<n>.steer`) and for the ship-fix hops of an issue run (the issue's task and file);
both go through `run_steer::Steering::hop`. A queued job is gated on `Blocked by:` when it is
drained, against the repo `gh` resolves in the queue's repo root (an inherited
`GH_REPO` is not read; `ORCH_FRONTIER=0` disables the gate).

The grounding verifier and the integrator (slice 2 of #681, `cdamux-core::grounding`) are task
kinds of that loop, ported from `orch_graph_verifier_pass` and `orch_integrator_agent_run`:

- `kind=verify` is a child of the issue task. It passes only when the verifier agent exits 0
  and leaves `.orch/verifier-ok`; markers of an earlier pass are removed first. A failure is
  class `quality`: the loop retries once at the same tier with `.orch/verifier-fail` (the
  quoted hunk) appended to the prompt, then stops rc 4. It never raises the tier.
- A missing `verifier.md` or `integrator.md` blocks (fail closed, rc 5), also for the
  integrator, which the bash script skipped silently.
- `kind=integrate` waits for its issue tasks (`depends`) and aggregates them (`aggregates`,
  which does not gate). It runs on a detached worktree of HEAD
  (`.orch/worktrees/integrator-<run>`), so it cannot move or push the default branch; its
  report and `integrator-ok` are copied to `<repo>/.orch`. Its tier is `small` unless set.
- Waivers are the bash ones: `ORCH_GRAPH_VERIFY=0|off` skips the verifier;
  `ORCH_GRAPH_INTEGRATOR=off`, or `auto` (default) with a single issue, skips the integrator.

A run appends `verify.start` and `verify.end` to the event log (fail-open): `level`,
`heavy`, `cmd_ref` (where the command came from: `env:ORCH_VERIFY`, `AGENTS.md:verify-pr`,
`.cda/verify.toml:gate`, `AGENTS.md:verify`, `heuristic`, `allow-no-verify`), `cmd` (only
up to 2 KB), and on the end `rc`, `class` and `log_ref`. `class` is `ok`, `product`,
`hostlab` (the bash classes `lab-up`, `lab-down`, `compose`, `containers` and `daemon`,
kept in `detail`) or `infra` (the command could not be started)
([ADR-020](../foam/decisions/ADR-020-orch-run-liveness.md),
[ADR-031](../foam/decisions/ADR-031-cdamux-run.md)).

**Heavy steps.** A verify whose role is `gate`, or whose command contains a
line that is `heavy` or starts with `heavy ` / `heavy:`, takes a host-wide
slot under `$CDAMUX_HOME/heavy` (`ORCH_HEAVY_SLOTS`, default 1). The marker
is removed before the command runs. Other verifies do not take a slot, so
agents keep coding while one Nix build, lab, or Gradle test runs. A waiter
sets its progress phase to `verify-wait`. Heartbeats report `phase=verify-wait`,
and that phase wins over a newer sibling. The wait runs in the orchestrator
after the agent CLI returns, so it is not part of grok's
`--background-wait-timeout`. The silence watchdog does not count seconds while
that worker's phase is `verify-wait`. A dead holder's pid (or a zombie) frees
only that pid's directory (`slot-<n>.<pid>`), so a successor that already
published its own pid is left in place.
`cdamux verify` takes the same slots (same `slot-<n>.<pid>` files and liveness rules,
so a bash `orch.sh` run and a Rust verify share one pool) and takes the slot before
`verify.start`, so start..end times the run, not the queue. Each transition appends
`lock{name: heavy, action: acquire|wait|release, path, holder}` (`holder` is the pid;
`wait` once per queue, fail-open).
([ADR-026](../foam/decisions/ADR-026-heavy-verify-lock.md))

**Sprint gate.** `orch.sh --gate-batch <PR…>` (not combined with `--mode`)
merges those PR heads, in the order given, into a local branch
`integration/<ORCH_RUN_ID>` (`git merge --no-ff`, never rebase) and runs
`verify-gate` once on that tree. Stdout is one `integration: integration/<id>`
line and one `verdict PR #<n> pass|fail|unknown` line per PR, in the order
given. Exit 0 when every verdict is `pass`. On a red gate the branch is the full
merge, including the failing PR. A red full merge checks the base,
then adds PRs one by one on the passing prefix: the PR that turns the gate red
is `fail`, and later PRs are judged without it so the others can still merge.
A red base prints `gate: base failed` on stderr and marks every PR `unknown`
(exit 1). A content conflict stops before `verify-gate` and prints
`conflict: PR #<earlier> #<incoming>` on stderr (exit 3); no integration
branch is left. The command does not merge any PR into the default branch and
does not call `gh pr merge`. Merge those `pass` PRs in the printed order only
through the existing ADR-016 path (`merge-lock.sh`, or the owner). With
`origin`, the base is `origin/<default>` after fetch. Without `origin`, the
base is the current branch. The full-run log is `.orch/gate-verify.log`.
`--dry-run` prints only `gate-batch branch=integration/<id> prs=…` and does not
merge or verify. Ready-pickup still runs `verify-gate` once per issue when
that level is declared; `--gate-batch` is the one gate for a set of open PRs.

```bash
bash "$SKILL/scripts/orch.sh" --repo "$REPO" --gate-batch 12 15 18
```

**Verify is fail-closed.** When the command for that role cannot be found,
the issue ends `blocked` with
`verify: no command (add 'orch: allow-no-verify' to the issue body to skip)`.
Put the literal `orch: allow-no-verify` in the issue body to accept `true` for
that issue (e.g. docs-only repos), or set `ORCH_VERIFY` to a command. The marker
is ignored when the issue author is not `OWNER`/`MEMBER`/`COLLABORATOR`.
A verify failure whose failing step is lab up, lab down, compose, missing
containers, or an unavailable podman or docker daemon ends the issue `blocked`
with one parent `kind=report` naming that class and the issue id; a product-test
failure in the same command still enters graph-fix.

### Watch progress (agents / humans)

While orch runs, poll machine-readable status (updated on every phase change;
CI heartbeats ~30s):

```bash
ls "$CDAMUX_HOME/runs"             # orch runs (Fleet / API source of truth)
cat .orch/run/<issue>.json         # one worker
tail -f .orch/orch-<issue>.log     # if you tee'd a log
```

Each worker entry also has `phases`: one `{phase, started_at}` (epoch seconds) per
phase change, oldest first; `pending` resets it. cdamux builds its step bar and
durations from it. `cli`, `model`, `effort` and `tier` record what the worker's
own agent (not its reviewer / verifier) last ran; `effort` is absent when the CLI takes
none, and `pending` clears them for a new run.

Empty `gh pr checks` without `ORCH_ALLOW_NO_CHECKS=1` / `orch: allow-no-checks`
exits immediately with status `none` (does not wait for CI that will never start).

### Lock queue (exit 75)

One run per repo holds `.orch/orch.lock` (ADR-002). `orch-lock-retry.sh` hands a
job to that run instead of waiting (ADR-020 amendment 2026-12-11, PLAN-549):

```bash
bash orch-lock-retry.sh --repo <repo> --mode ready-pickup --issue 12 --issue 15
# lock held → "queued for run <id> (job <job>)", exit 0
```

- **Job file**: `.orch/queue/<job>.json` (mode, issues or PR, requester =
  `$CDAMUX_AGENT_ID`, an allowlisted env: `ORCH_AGENT`, `ORCH_MAX_ITER`,
  `ORCH_FORCE_CLEAN`, `ORCH_SILENT_GRAPH_SECS`, `ORCH_HEARTBEAT_SECS`,
  `ORCH_CI_TIMEOUT`, `ORCH_TIER`, `ORCH_TIER_MAX`). `--agent`, `--max-iter` and
  `--force-clean` map to that env; `--max-parallel` and `--fail-fast`
  follow the holder (the `orch-lock-retry.sh` shim accepts `--no-progress` and
  `--no-graph` and drops them: cdamux has no such switch). `--sandbox` is refused.
  `--graph-plan` is not queueable: it takes the wait + one retry fallback, as
  does an unwritable queue. Invalid files move to `.orch/queue/bad/`.
- **Drain**: the holder (ready-pickup, pr-fix, or `orch.sh --mode drain`) claims
  jobs into `.orch/queue/claimed/<run_id>/` at start, between pool slots and
  until the queue is empty. Its own workers and the queued ones share
  `--max-parallel` (`ORCH_MAX_PARALLEL`, default 3). Queued ids never join the
  holder's own issues: its `--fail-fast`, summary and exit code see only its own
  work.
- **Messages**: a queued worker's `done` / `blocked` / `error` go to the job's
  requester, then one `report` `job <job> finished in run <id>`. An issue or PR
  another run already owns gets one `report` `#N not queued: already in run
  <id>`; a held `Blocked by:` issue gets one `error`. Same-repo `#N` and
  cross-repo `owner/repo#N` are both checked; a ref `gh` cannot resolve is
  reported as not found, not as an open issue.
- **Durable**: jobs survive the run. Each holder requeues claims of other runs
  whose workers are gone (`<job>.json.<id>.pid`), never one with a live worker.
  No detached waiter: a job left when the holder releases waits for
  `cdamux run drain` (`--job <id>` waits for one job, bounded by
  `ORCH_QUEUE_WAIT_SECS`, default 14400, then tells the requester once).
- `orch.sh --mode drain` (`cdamux run drain`) has no own work: it exits 0 when the
  queue was drained, whatever the workers did.
- Tuning: `ORCH_QUEUE_POLL_SECS` (holder poll, default 1),
  `ORCH_QUEUE_WAIT_POLL` (waiter poll, default 2).

#### `cdamux run` holder and queue ([PLAN-680](../foam/archive/plans/PLAN-680-cdamux-merge-locks-queue.md) slice 2, [ADR-032](../foam/decisions/ADR-032-cdamux-merge-locks-queue.md))

`cdamux run --mode pr-fix` and `cdamux run --issue N` take the same `.orch/orch.lock` as
`orch.sh`, so the two engines exclude each other on the same files; a worker never starts twice
for one id. (`--issue` queues a `ready-pickup` job with `issues: [N]`; `--under-run` applies to both.)

```bash
cdamux run --repo <repo> --mode pr-fix --pr 58 --agent CMD            # lock held: exit 75
# orch: lock held by run <id> (<path>) on stderr
cdamux run --queue --repo <repo> --mode pr-fix --pr 58 --agent CMD    # lock held: queued, exit 0
# queued for run <id> (job <job>)
cdamux run drain --repo <repo> [--max-parallel 3]                    # one pass as the holder
cdamux run drain --repo <repo> --job <job>                           # the waiter, bounded
cdamux proj locks [--json]                                           # holders and queue
```

- **Same layout, both engines**: `.orch/queue/` (`<job>.json`, `claimed/<run_id>/`, `bad/`,
  `holder.pid`) and the job format are those of `lib/queue.sh`. A job queued by
  `orch-lock-retry.sh` is drained by a `cdamux run` holder, and the reverse. A job is data: env
  keys pass the allowlist above, ids a pattern; run-scoped variables are not inherited by the
  workers it starts.
- **`--queue`** (without it, a held lock is exit 75 and nothing is queued): enqueue for the holder,
  report `orch: queued job <job> for run <id>` to the requester (`$CDAMUX_AGENT_ID`), exit 0. The
  lock is tried once more after the enqueue, and a free one drains the job at once, so a holder that
  released in between never strands it. A job that cannot be written falls back to waiting for the
  lock (bounded by `ORCH_QUEUE_WAIT_SECS`), then one run; a lock still held is exit 75.
- **Drain**: the holder claims jobs by rename and requeues the claims of a dead run at start,
  and while its own run goes on starts each queued id as a child `cdamux run` in a pool of
  `--max-parallel` (default 3). An id the holder or another run owns is reported, not run;
  an open `Blocked by:` issue holds the job, the repo being `GH_REPO` or the one `gh` resolves
  (`ORCH_FRONTIER=0` skips). A job's worker
  lines (`done`, or `error` with the exit code) and the closing `report` go to its requester, never to
  the holder's parent.
- **No detached waiter**: a job left when the holder releases (or one enqueued after its last
  pass) waits for `cdamux run drain`. `--job <id>` is the waiter for the scheduler: it loops
  while the job exists, waits while a holder or a worker is alive, drains when the lock is free,
  and after `ORCH_QUEUE_WAIT_SECS` with neither tells the requester once and exits 1.
- A `cdamux run` holder claims `pr-fix` and `ready-pickup` jobs (since #757 the issue run ships
  its PR itself). A job enqueued just before the holder releases gets one more pass, so none is
  stranded.

## Ready pickup (`cdamux run --watch`)

One tick (ADR-002, ADR-015 decision 1; replaces `orch-auto.sh`, which is now a shim over `cdamux run --watch`, ADR-033 decision 8):

1. Lists Ready cards from `foam/board/` (`cda-kanban` `foam-board.sh list-ready --json`; no GitHub
   Projects), ordered by priority (P0 first, board order within a priority).
2. Skips, with a reason on stderr (`skip #<id> (<reason>)`): `triage:ready-for-human`, an open
   blocker (`Blocked by:`), an open PR on `feat/<id>-issue-<id>`, a card without a resolvable spec
   (same resolution as `cdamux task pick`), and a card claimed by another watcher. A failed
   label, blocker or PR lookup skips the card (fail closed). Foam-only slugs skip the label and
   blocker lookups.
3. Claims up to the cap (`ORCH_MAX_PARALLEL`, default 1) with a lease (`task.claim`,
   `ORCH_WATCH_LEASE_SECS`, default 6 h), so two concurrent watchers never start one issue; the
   cards past the cap report `cap N reached`.
4. Queues the claimed cards as one `ready-pickup` job and drains the queue (`cdamux run drain`
   rules): the holder of the run lock drains it, else this tick does.

No daemon: a timer or the orchestrator pane calls it. `--once` ends after one tick, otherwise it
repeats every `ORCH_WATCH_POLL_SECS` (60). `--dry-run` (one tick) prints the ids that would
start and claims nothing. `ORCH_AGENT` (or `--agent`) is required: exit 2 without, as there is no
parent session to inherit a CLI from (ADR-010).

```bash
cdamux run --watch --once --dry-run --repo /path/to/repo
cdamux run --watch --once --repo /path/to/repo
```

Board listing uses `cda-kanban` `foam-board.sh`. Override the path with `ORCH_FOAM_BOARD` (or legacy
`ORCH_GH_BOARD`) for tests or a custom layout.

### Systemd (opt-in)

Templates: `skills/core/cda-dev/templates/systemd/`. **Not** enabled by
`install.sh`.

```bash
mkdir -p ~/.config/systemd/user
cp "$SKILL/templates/systemd/cda-orch-auto."{service,timer} ~/.config/systemd/user/
cp "$SKILL/templates/systemd/cda-orch-auto.env.example" ~/.config/cda-orch-auto.env
# Edit ORCH_REPO, ORCH_AGENT (required: orch-auto exits 2 without it) and PATH
systemctl --user daemon-reload
systemctl --user enable --now cda-orch-auto.timer   # AFK ON
systemctl --user stop cda-orch-auto.timer            # free this machine
```

Prefer a **dedicated host** (clone + `gh auth` + agent CLI) when the laptop
should stay free for interactive work.

## Worker function export

Sandbox and `bash -c` workers need harness functions (`orch_*` / `_orch_*`) via
`export -f`. `orch_export_functions` discovers them with `declare -F` only (not
`compgen`, which some agent shells lack) and asserts that a child bash can
`type orch_loop_worker` before invoke. If that assert still fails, use the
skill-only path or `cda-graph` [`graph-node.sh`](graph-orchestration.md) with a
Cursor Task instead of relying on the harness `bash -c` worker.

## Headless (no Kanban)

```bash
bash "$SKILL/scripts/headless.sh" --prompt "fix the flaky auth test" --dry-run
bash "$SKILL/scripts/headless.sh" --prompt-file ./task.md --max-iter 5
```

## Triage handoff

1. Groom with skill `cda-triage` until `ready-for-agent` + Status Ready + brief.
2. Either run orch manually, or enable orch-auto / the timer.
3. Review the PR; merge yourself.
