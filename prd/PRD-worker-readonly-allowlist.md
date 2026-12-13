# PRD — cdamux workers run read-only commands unattended

- **Status**: approved (maintainer decisions 2026-12-10, final: scope A, method A)
- **GitHub**: none (foam-only card, ADR-016)
- **Date**: 2026-12-10
- **Tags**: #product #cdamux #security

## Problem

A Claude worker runs in `dontAsk` mode behind the push guard (ADR-019). Commands that only
read the repo or GitHub are still denied, either because no allow rule covers them or
because a text rule of the guard matches a word inside their arguments. Each denial costs
an `ask`, a 15-min blocked `error`, or a maintainer action. The
[[PRD-worker-writer-flow-unattended|writer flow]] fixed the writing steps; this PRD covers
reading.

## Decisions (maintainer, 2026-12-10)

- **Scope A**: read-only commands, plus two writer gestures:
  `gh pr edit <n> --body-file <file>` is allowed, and the worker prompts tell
  `gh pr create` to always pass `--head <own>`.
- **Method A**: a systematic audit of every recorded denial, not one fix per report.

## Decision (maintainer, 2026-12-11)

- One `gh api` read is in scope: `gh api repos/<this repo>/compare/<base>...<head>`, GET
  only, with no flag. Every other `gh api` form stays a non-goal.
- **"docker b"**: `docker ps|logs|inspect` are not allowed globally; a project opts them
  in with `[worker.projects."<path>"] allow`. `docker cp` is opt-in too, from a container
  into the worker's worktree only.

## Goals

- [ ] A worker lists, searches and shows repo and GitHub state with no denial.
- [ ] A worker updates a PR body by number.
- [ ] Nothing newly allowed writes a file, moves a ref or runs another program. One
      exception, off by default: an opted-in `docker cp` creates files in the worktree.
- [ ] The per-project opt-in works the same for `cdamux worker spawn` and `orch.sh`
      workers.

## Non-goals

- Other writer commands (see "Out of scope" in the audit).
- `gh api` in every form except the compare read above (R8).
- `gh issue create|comment`, `git cherry-pick`, `git worktree add|remove`.
- Making the guard parse shell (ADR-019 amendment 2026-11-24 stands).
- Porting the guard to Rust (card 534, PR #542).
- A global `docker` allow rule; `docker exec|run|rm|compose` or a copy into a container,
  even opted in.
- The per-project opt-in for non-Claude clients.

## Audit

Sources: worker reports (cdamux and `orch.sh` worktrees), the orchestrator's worker
friction recap of 2026-12-10, the cdamux events journal, and the live acceptance run in
[[../plans/PLAN-worker-writer-flow-permissions|PLAN writer-flow]]. Paths and names of
other projects are replaced by placeholders.

### Allow (reads repo or GitHub state only)

| # | Denied command | Denied by | Change |
| - | -------------- | --------- | ------ |
| R1 | `git grep -niE "<regex with * or [>" -- <paths>` | guard: git with globs | new read form; a quoted `* ? [` is not a glob |
| R2 | `git branch -r --list "origin/feat/<name>*"` | guard: git with globs | new read form (`--list` only) |
| R3 | `git ls-remote --heads origin` | no allow rule | new read form, `origin` only |
| R4 | `cat cdamux/config/worker-push-guard.mjs` | guard: text names a push | readers are judged by argv |
| R5 | `grep -nE "<regex naming push>" <guard file>` (two denials) | guard: text names a push | same as R4 |
| R6 | `grep -ohiE ".{0,140}(…).{0,160}" <journal files>` | don't-ask mode, cause not verified | reproduce, then add the rule |
| R7 | `git -C <path> worktree list --porcelain` | guard: git global option | plain `git worktree list [--porcelain]`; `-C` on a sibling worktree: see R9 |
| R8 | `gh api repos/<this repo>/compare/<base>...<head>` | no allow rule | new read form: own repo, no flag |
| R9 | `git -C <sibling worktree> status\|log\|rev-parse\|diff --stat\|diff --name-only\|branch --show-current\|worktree list` | guard: git global option | new read form, same-repo worktree only (amends K2) |
| R10 | `tmux ls` | no allow rule | bare form only |
| R11 | `cdamux worker ls` | no allow rule | read-only; exact flags verified at implementation |
| R12 | `git branch --merged`, `git for-each-ref` | no allow rule / not a read form | closed forms, no `--shell\|--perl\|--python\|--tcl` |

R9-R12: maintainer request of 2026-12-12 (a worker could not audit sibling worktrees).
`cd <path> && …` stays refused: a compound line whose later commands the guard would judge
against the wrong cwd.

### Already fixed (keep a regression test)

| # | Command | Fixed by |
| - | ------- | -------- |
| F1 | `gh issue list --state open --limit 60` (also with `--repo`, `--json`) | writer-flow allow rule |
| F2 | `git switch -c`, `git checkout -b`, `git apply`, `gh pr create`, the explicit own-branch push, the gh credential helper | writer-flow |

### Writer gestures in scope

| # | Command | Change |
| - | ------- | ------ |
| W1 | `gh pr edit <n> --body-file <file>` (guard: no PR number) | allow, `--body-file` only |
| W2 | `gh pr create` fails when the local branch name differs from the pushed one (a gh error, not a denial) | prompts always pass `--head <own>` |

### Keep refused

| # | Command | Why |
| - | ------- | --- |
| K1 | `env` | prints secrets, runs any command |
| K2 | `git -C <path> status` and other git global options | reaches any repo, whose config can run programs. **Amended 2026-12-12 (R9):** `-C` is allowed on a worktree of the same repo, read subcommands only; any other path, subcommand or flag stays refused |
| K3 | `git worktree add --detach` (reviewer verify) | writes a checkout outside the worktree and runs checkout hooks; a reviewer verifies in the writer's worktree. A dedicated rule is a separate card if it recurs |
| K4 | `git diff --output=<file>` | writes any file |
| K5 | `pnpm exec <tool>` | runs any package; the per-project opt-in exists |
| K6 | `--body-file` outside the worktree | exfiltration through a posted file |
| K7 | compound read lines with shell constructs (two reported, exact text not recorded) | the preamble asks for one plain command per call; literal `;`, `&&` and pipes already run |

### Out of scope (writer commands, recorded for a later card)

`gh issue create|comment`, `git checkout -B`, `git cherry-pick`, `git worktree remove`,
`rm <file of the worktree>`, `git switch -` and `git branch -D` (left out on purpose), a
report written under another checkout's `.orch/`.

### Docker (opt-in per project only, decision "docker b")

| # | Command | Change |
| - | ------- | ------ |
| D1 | `docker ps`, `docker logs`, `docker inspect` | none: the existing opt-in is the route, documented |
| D2 | `docker cp <container>:<path> <new path in the worktree>` | opt-in, plus a guard rule for the direction and the destination |
| D3 | copy into a container, destination outside the worktree, any `cp` flag (`-a` included), every other `docker` subcommand | refused by the guard |

`orch.sh` workers (ready-pickup, pr-fix) do not read `[worker.projects]` today (checked
2026-12-11): they must.

### Gaps found by comparing the guard with the template

The guard already accepts these reads, but no allow rule names them: `git status`,
`git ls-files`, `git rev-parse`, `gh pr status`, `gh run view|list`,
`gh release view|list`, `gh search`.

## Requirements

### Functional

- [ ] Read forms for `git grep`, `git branch`, `git ls-remote` and `git worktree list`,
      each with a closed flag list.
- [ ] A literal line made only of pure readers is allowed even when its text names a push.
- [ ] Sibling-worktree reads (R9) and the extra reads R10-R12, each with a closed form;
      `cd <path> && …` still refused.
- [ ] Allow rules for every row above marked "allow" and for the template gaps.
- [ ] `gh api` compare read (R8): any flag, other endpoint or other repo is refused;
      `Bash(gh api *)` is never an allow rule.
- [ ] `gh pr edit <n> --body-file <file>`: one number, one body file of the worktree.
- [ ] Both worker prompts: `gh pr create --head <own branch>`, and the numbered edit form.
- [ ] No `docker` rule in the templates; the opt-in route for `ps|logs|inspect` is
      documented.
- [ ] Guard rule for `docker` (D2, D3): holds whatever prefix is opted in.
- [ ] `orch.sh` worker and pr-fix workers honour `[worker.projects] allow`.

### Non-functional

- [ ] Still refused on every new form: `$`, backticks, redirections, unquoted globs,
      `xargs`, `eval`, `--output`, and any git or gh subcommand that writes.
- [ ] One test per allowed case and per still-refused case.
- [ ] Both `worker-settings.json` templates stay identical (ADR-019 point 3).
- [ ] Secret directories are no more readable than today.
- [ ] ADR-019 amendment.

## Assumptions (planner, stand unless the maintainer says otherwise)

| # | Assumption | Why it matters |
| - | ---------- | -------------- |
| A1 | Pure-reader lines skip the push-word rule | changes "push detection runs first" (amendment 2026-12-01). The line is literal, so a reader cannot run a push |
| A2 | `git ls-remote` is added | reverses "Not added" (amendment 2026-12-10): closed flags and the literal `origin` shut out `--upload-pack` and `ext::` |
| A3 | The template gaps are added although no denial was recorded for them | method A |
| A4 | `git worktree add` stays refused (K3) | the maintainer's note said "probably keep out" |

## Residual risk

With a number, a worker can rewrite the body of **any** PR of its own repo. ADR-019
already says "own PR only" is not a real boundary for `gh pr edit` (a checkout of another
PR changes the target).

A project that opts in `docker` commands gives its workers the Docker socket, which is
**root-equivalent**: the guard narrows the command line, it is not a sandbox. `docker
inspect` prints a container's environment, **secrets included**, and `docker logs` and
`docker cp` can bring more into the worker's context or worktree. ADR-019 gets an
amendment at implementation.

A worker can read the status, log and diff statistics of every sibling worktree of its
repo, other workers' unpushed work included, and `tmux ls` shows the operator's other
sessions. Reads only; `status` and `diff` need `--no-optional-locks` so they do not touch
a sibling's index (Q5b, decided).

## Related project memory

- ADRs: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (amendments
  2026-11-24, 2026-12-01, 2026-12-07 "allowlist gap audit", 2026-12-10),
  [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]]
- PRDs: [[PRD-worker-writer-flow-unattended|writer flow]],
  [[PRD-533-node-free-kit-hooks|PRD-533]] (Rust guards)
- No open issue or PR covers this (checked 2026-12-10)

## Open questions

None. Decided by the maintainer on 2026-12-12 (PR #583):

- **Q5b:** `status` and `diff` on a sibling require `git --no-optional-locks -C …` (they
  refresh the sibling's index and can race its worker); the plain form is refused.
- **Q6b:** `tmux ls` is kept although it lists other projects' sessions.

## Success metrics

- A planner or reviewer worker finishes with no read-only denial.
- Every refused-command test that passes today still passes, except the two
  `gh pr edit <n> --body-file` expectations.

## Implementation pointer

[[../plans/PLAN-worker-readonly-allowlist|PLAN worker-readonly-allowlist]]

## Addendum (maintainer order, 2026-12-13): release download and `--git-path`

| # | Command | Denied by | Change |
| - | ------- | --------- | ------ |
| R13 | `gh release download <tag> --repo <r> -p <pat> -D <dir>` | no allow rule (not reproduced) | allow rule; `-D` inside the worktree required |
| R14 | `git rev-parse --git-path <name>` | no allow rule (not reproduced) | read-only git form, allow |

R13 writes files, so it is a second exception to the goal "nothing newly allowed writes a
file". Unlike `docker cp` it is on by default, and it writes only inside the worktree.

- [ ] R13 is refused without `-D`, and for an absolute path outside the worktree, a `..`
      escape or a symlink that leads out.
- [ ] One test per allowed form and per refused escape.
