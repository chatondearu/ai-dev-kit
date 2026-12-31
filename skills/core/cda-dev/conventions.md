# Dev orchestrator — conventions

## Modes

| Mode | Requires | Creates |
| ---- | -------- | ------- |
| `intake` | User GO on epic breakdown | Ready child cards; 2+ children: epic issue, approved PRD, plan |
| `ready-pickup` | Ready cards with `## Acceptance` (or a brief / plan) | Nothing (validate only) |
| `pr-fix` | Open PR number/URL | Nothing (validate only) |

## Foam vs Kanban mapping (batch mode)

| Layer | Artifact | Rule |
| ----- | -------- | ---- |
| Epic | Parent GitHub issue | Umbrella; lists children; not claimed by workers |
| Product spec | **One** `foam/prd/PRD-<epic#>-slug.md` | Status `approved` after user GO |
| Implementation | **One** `foam/plans/PLAN-<epic#>-slug.md` | One `## Slices` row per child; ADRs in constraints |
| Work units | Child cards (+ optional issues) | The contract: `## Goal` + `## Acceptance`; **Ready** before dispatch |
| Execution | `foam/board` card status | Ready → In progress → In review → Done |

A single child has no epic, PRD or plan (unless it carries an architecture
decision): its card is the contract.

## Parent / child issues

### Parent (epic) body (minimum)

```markdown
## Epic
<one paragraph>

## Children
- #N — <title>
- #M — <title>

## PRD
`foam/prd/PRD-<epic#>-slug.md`

## Non-goals
- …
```

### Child body (minimum)

```markdown
## Parent
#<epic#>

## Goal
…

## Acceptance
- [ ] …

## Plan
`foam/plans/PLAN-<epic#>-slug.md` § Slice <n>

## PRD
`foam/prd/PRD-<epic#>-slug.md` (epic)
```

The child's card carries the same `## Goal` and `## Acceptance`, and **must link the
epic plan** on its own line:

```markdown
Plan: [[../plans/PLAN-<epic#>-slug]] § Slice <n>
```

`cdamux task pick` reads the card, not the issue body: without this link the child runs
in the `fast` lane and its worker never sees the plan, PRD or ADR constraints. Use the
wikilink; a path in backticks is not resolved.

Add `Blocked by: #<n>` on its own line when the child depends on another child
in this repo, or `owner/repo#N` when the blocker is an issue in another repo
(see **Blocking edges and the frontier**). Omit the line when nothing blocks it.

Link children from the parent and parent from each child. Prefer a board
"Parent issue" field when the project has one; otherwise body links are enough.

## Naming

Follow `cda-kanban` conventions:

- Issue titles: `<type>(<scope>): <imperative short description>`
- Branches: `<type>/<child#>-<slug>`
- One child = one branch = one PR (`Closes #<child#>`)
- Never share a branch across workers

## Run ledger

Master keeps a session ledger (chat or repo file under `.orch/` if useful):

See [templates/run-ledger.md](templates/run-ledger.md).

Worker report shape (required):

```json
{
  "issue": 42,
  "pr_url": "https://github.com/org/repo/pull/99",
  "status": "done",
  "checks": "green",
  "reason": null
}
```

`status`: `done` | `blocked`  
`checks`: `green` | `red` | `none` (required, see `templates/worker-result.schema.json`)  
On `blocked`, `reason` is a short English sentence; `pr_url` may be null.

## Worker status (ledger)

| Status | Meaning |
| ------ | ------- |
| `pending` | Not dispatched yet |
| `running` | Worker claimed / implementing |
| `review` | Independent reviewer agent running (`prompts/reviewer.md`) / fix iteration |
| `ci` | Waiting on remote checks (`gh pr checks`) |
| `done` | PR open, checks green, card In review |
| `blocked` | Needs human; see reason |

## Exit criteria

A worker is **done** only when its PR is open, the **independent review**
wrote `approved` to its verdict file, **and** `gh pr checks` reports green
(or the run is **blocked** with a documented reason). Then **merge only** if
every path in the GitHub PR diff **and** the worktree merge-base…HEAD diff is
the ADR-016 allowlist (`foam/board/**`, `prd/`, `plans/`, `foam/decisions/`,
other foam except `foam/out-of-scope.md` and `foam/features/**`). The merge (`orch_merge_pr`) holds
`.orch/merge.lock`, fetches `origin/<default>` (resolved, never assumed `main`),
rebases + re-runs verify-gate + pushes the feature branch (lease on the old head)
when it is behind, refuses `mergeable=UNKNOWN`, and runs
`gh pr merge --rebase --match-head-commit <verified HEAD>`. A repo without
rebase merges or any failed step is an `error`, not `done`. Merges by hand go
through `cdamux merge --repo <repo> --allow-paths any <N>` (same lock, fetch, a
clean behind PR rebased + light-verified + pushed by the command, a conflict
refused, `--rebase --match-head-commit`; after a successful merge the
lock is released and `cdamux board reconcile --pr` runs once). Every merge needs an
`approved` or `skipped` review verdict for the PR head (`cdamux run --mode review --pr <N>`
records one; `--no-verdict "<reason>"` is the maintainer's logged override, refused to
workers). Otherwise leave the PR open for the maintainer. Never force-push to the default branch.

PR status reports: list PRs with `state` in the output
(`--json number,state,title`), a header line between chained listings; before
calling a PR stuck or unmerged, read `gh pr view <n> --json state,mergedAt,mergeable`
(`mergeable: UNKNOWN` on a `MERGED` PR is normal).

A `cdamux run` that does not end done leaves its task `blocked` with the reason in the
message, and tells its parent once with `kind=error`.

## Ready-pickup flow (ADR-006)

1. Worktree + branch `feat/<id>-issue-<id>`; render `prompts/worker.md`.
2. **Worker loop** (`orch_loop_worker`, ceiling `ORCH_MAX_ITER`, one same-tier quality retry per ADR-024): agent → verify.
   The iteration command is the `worker` role (`verify-slice`, else the legacy command).
   When `verify-pr` is declared it runs after a green slice and before the grounding verifier;
   a failure retries like a failed verify. `verify-gate` is not run here (it is absent
   from `.orch/verify.log`).
   A failed verify re-prompts the agent with the **last 40 lines** of the verify
   output (`## Previous verify output (failed)`), never the same prompt blind.
   The grounding verifier (`prompts/verifier.md`) runs after a green verify.
3. **PR must exist** on the branch, else `blocked`.
4. **Independent review gate** (also run by `pr-fix`): `prompts/reviewer.md`
   rendered into a fresh prompt and run in a fresh agent call at the reviewer
   tier (default `large`). Prompt and verdict live in a `mktemp -d` dir outside
   the worktree and `.orch/` (path passed through the environment, hidden from
   the agent's own environment, removed after). The verdict is read only from
   that file, `approved`, `changes_requested`, `simplify` or `error`, never from stdout.
   What blocks in each round: `cda-review` § Rounds. `simplify` → `blocked` at once.
   A missing or unreadable verdict is `error`: `blocked` at once, no fix iteration.
   `changes_requested` → **one** fix iteration whose prompt carries the findings
   (`.orch/worker-prompt-review-fix.md`) → one re-review → still
   `changes_requested` → `blocked`, reason `review: changes_requested`.
5. When `verify-gate` is declared and `ORCH_VERIFY` is unset, run role `gate`
   once (after review, including a review-fix loop). This runs when the branch
   is already up to date and when the ADR-016 merge is skipped. Output is
   `.orch/gate-verify.log`. A failure ends the issue `error`. The behind-rebase
   inside `orch_merge_pr` runs the same role again.
6. CI checks (`ORCH_CI_TIMEOUT`, default 1800 s; a timeout is reported apart
   from a red check) + `MERGEABLE` → if ADR-016 allowlist, the pre-merge rule
   above then `done`; else `done` with the PR left open.

## Verify resolution

`orch_resolve_verify <dir> [role]` picks a command for `worker` (default),
`pr`, or `gate`. `worker` and `pr-fix` use `verify-slice`. `gate` runs once
on the orchestrator after review, and again after a behind-rebase. It is
never selected for another role. Under `ORCH_VERIFY_TRUST=untrusted`, an
explicit level the allowlist rejects is replaced by the legacy command when
that command is allowlisted.

For that role, in order:

1. `ORCH_VERIFY` (every role).
2. The level line in `AGENTS.md`: `verify-slice:`, `verify-pr:`, `verify-gate:`
   (optional leading `- `). Else the same key in `.cda/verify.toml`
   (`slice`, `pr`, `gate`, or the `verify-*` names, one `key = "command"` per
   line). An `AGENTS.md` line wins. A missing level does not borrow another.
3. Legacy command, when that level is unset: a fenced block under a heading or
   bold line containing **Verify** (`## … Verify …` / `**Verify …**`) — every
   line runs under `set -e`; this **beats** a `verify:` line. The section ends
   at the next heading of the same or a higher level (a bold-line section: at any
   heading or bold line), so keep the block right under it. Then a
   `verify: <cmd>` line, then a fenced / inline `nix develop`, `npm test`,
   `pnpm test`.
4. Repo heuristics: flake + `package.json`/`Makefile`, `pnpm-lock.yaml`,
   `package.json`, `Makefile`, `Cargo.toml`.
5. **Nothing found → fail closed**: the worker is `blocked` with reason
   `verify: no command (add 'orch: allow-no-verify' to the issue body to skip)`.
   The literal `orch: allow-no-verify` in the issue body keeps the old `true`
   behavior for that issue (harness sets `ORCH_ALLOW_NO_VERIFY=1`) only when the
   issue author is `OWNER`/`MEMBER`/`COLLABORATOR`.

`cdamux merge`, after a rebase, is stricter: it reads the command on the base branch
and never takes one from prose (`cdamux/docs/merge.md`).

`--dry-run` prints `verify[worker]:`, `verify[pr]:` and `verify[gate]:`.

## Worktrees

Path pattern: `.orch/worktrees/<issue_or_pr>-<slug>/`

`cdamux` excludes `.orch/` in the repo's `info/exclude` when it creates it, so worktrees and
ledger artifacts stay local. Where something else creates `.orch/`, add it to `.gitignore`.

Prune leftovers (dry-run default):

```bash
cdamux run cleanup --repo DIR --dry-run
cdamux run cleanup --repo DIR --apply
```

## Environment defaults

| Variable | Default | Meaning |
| -------- | ------- | ------- |
| `ORCH_MAX_PARALLEL` | `3` | Workers the run lock holder runs at once, its own `--issue` and queued jobs together (`--max-parallel` wins); cards per `--watch` tick default to `1` |
| `ORCH_MAX_ITER` | `10` | Ceiling on verify/fix attempts per worker; the loop allows one quality retry (ADR-024) |
| `ORCH_FRONTIER` | `auto` | Frontier gating on blocking edges; `0` = dispatch every requested issue regardless of blockers |
| `ORCH_ALLOW_NO_CHECKS` | `0` | If `1`, empty `gh pr checks` counts as green. Else empty → fail-fast `none`. Also: `orch: allow-no-checks` in `AGENTS.md`. |
| `ORCH_COPY_ENV` | `0` | If `1`, copy repo `.env` into each worktree |
| `ORCH_MIN_FREE_GIB` | `40` | Refuse a new worktree below this free space (GiB) plus the checkout size, or when `df` fails; `0` = off (ADR-017) |
| `ORCH_BOARD_RECONCILE` | `1` | `cdamux board reconcile --pr` after `cdamux merge` releases the lock; `0` = off (ADR-016 §3b) |
| `ORCH_VERIFY` | _(unset)_ | Override verify command for every role (must be allowlisted when `ORCH_VERIFY_TRUST=untrusted`) |
| `ORCH_VERIFY_TRUST` | `trusted` | `untrusted` in pr-fix: refuse a non-allowlisted command. An explicit level the allowlist rejects falls through to the legacy command when that one is allowlisted (`bash scripts/check.sh`, `bash scripts/verify.sh`) |
| `ORCH_ALLOW_NO_VERIFY` | `0` | Set by orch from `orch: allow-no-verify` in the issue body (trusted author only): missing verify command → `true` instead of `blocked` |
| `ORCH_GRAPH_VERIFY` | `1` | Grounding verifier agent on the open PR; `0` disables (ADR-006) |

Graph orchestration cookbook: [doc/graph-orchestration.md](../../../doc/graph-orchestration.md).

## Parallelism

- Default concurrent cap: **3** (`ORCH_MAX_PARALLEL`; `1` for `--watch`): `1` runs workers one after the other.
- When `ORCH_MAX_PARALLEL` **> 1**, `cdamux run` runs a **job pool** (up to N
  concurrent workers, overflow queued), one git worktree per issue.
- **`--graph-plan`**: tasks share one worktree and run one at a time, in `deps` order.
- **Path overlap → stack, don't fan-out.** If two children will touch the same
  paths (or the same feature surface), do **not** dispatch them in parallel from
  the same `main`. Prefer a `Blocked by:` chain (B waits for A to merge) or an
  explicit **stack** (B's branch is cut from A's branch / PR). The maintainer
  often rebases when merging; parallel PRs on shared files become CONFLICTING
  after the first merge (dogfood: #268/#269 → PR #280 dirty on main).

## Blocking edges and the frontier

Hard dependencies are **first-class**, not managed by hand. When the breakdown
marks that child B needs child A, still create both issues, and record the edge
on B's body:

```
Blocked by: #<A>
```

`cdamux run` computes the dispatchable **frontier** before every `--issue` run:
a requested child is dispatched only when **every** issue on its `Blocked by:`
line is closed. Tokens are same-repo `#N` and cross-repo `owner/repo#N`
(`gh issue view N --repo owner/repo`). Children with an open blocker are **held**
(progress `blocked`, reason `waiting on #…`), not dispatched; they become
takeable on a later run once the blocker closes. A ref `gh` cannot resolve is
held too, and the log says `blocker owner/repo#N not found` instead of treating
it as open. If *every* requested issue is held, the run exits non-zero with
"no frontier". This is the same `Blocked by:` convention `cda-explore` uses, so
a decision that graduates into work keeps one dependency language end to end.

Gating is skipped in `--dry-run`, when `ORCH_FRONTIER=0`, or when `gh` is
unavailable. It is **fail-closed**: an issue whose body can't be fetched is held
(`body-fetch-failed`); a blocker whose state can't be read is held as not found.

## Claim protocol

`cda-kanban` `foam-board.sh` (ADR-016). GitHub Projects is not SoT.

1. Child must be **Ready** on `foam/board`
2. `foam-board.sh claim <id>` — writes `in-progress`; comments `Claimed for implementation.` only when `github_issue` is set
3. Commit the card file before the first product commit
4. After PR → `foam-board.sh set-status <id> in-review` (commit the card)
5. Never `gh issue create` for foam-only cards

Epic parent is not claimed for implementation.

## GO gate

User GO means:

- Epic breakdown accepted
- Epic PRD may be written as **`approved`**
- Children may be set **Ready** and workers may start

Revise + re-present the breakdown if the user rejects GO.
