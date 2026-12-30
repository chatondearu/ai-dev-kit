---
title: "fix(orch): pr-fix commits before verify, and close the guard gaps from 2026-12-13"
status: backlog
priority: P2
updated: 2026-12-31
---

**Split 2026-12-31** by the [[../plans/PLAN-factory-throughput|factory plan]]. Items 1 and 2 ship with
[[factory-1-5-pr-fix-says-why]], item 7 with [[factory-1-11-spawn-irritants]], item 8 with
[[factory-1-7-digest-reap-truth]]. Item 5: only its reads, with [[worker-readonly-allowlist]]
(decision D3); its write forms are dropped. Items 4 and 6 stay here.

## Goal

A pr-fix iteration commits and pushes its fix before the verifier runs, stops
on a conflicted rebase, and the worker frictions below are either allowlisted
or explicitly kept refused.

## Context

Hit on 2026-12-13/14. Already carded, so item 3 and part of item 5 only link:

- Conditional `test.skip`: [[verifier-waivers]] (ready).
- `gh pr edit <n> --body-file`: [[worker-readonly-allowlist]] (ready).
- `foam-board.sh set-status` and `gh run view --log`: accepted on
  [[worker-flow-parity]] (done) and still denied in the forms below.
- pr-fix tmux registration is a different gap: [[orch-prfix-tmux]].
- Doc-only re-verify is a different gap: [[orch-verify-doc-only]].

Proposals in item 5 are the recommended allowlist. A maintainer can override
them before the card moves to Ready.

## 1. Fixes left uncommitted

**Observed.** pr-fix loops often end "review fix iteration failed" or
"grounding verifier failed" with the fix still uncommitted in the worktree.
Seen on three runs against a consumer project (its PRs 312, 319 and 324;
not kit PRs — kit #312 and #324 are other changes, and #319 does not exist
here). The fix worker does not commit and push before
the verifier, or the verifier runs on a stale HEAD.

**Expected.** The verifier and the reviewer run on the commit that contains
the fix, and that commit is on the PR branch. A dirty tree is its own failure,
not a verifier failure.

**Acceptance.**

- [ ] A pr-fix fixture whose agent edits a tracked file and exits clean has
      that edit in `HEAD` before the grounding verifier starts
- [ ] The verifier's `HEAD` equals the PR branch tip
- [ ] An agent that exits with a dirty tree and no commit fails the run with
      the dirty paths named, and the verifier is not started

**Test idea.** Shell test under `skills/core/cda-dev/scripts/tests/`: a fake
agent writes a file and does not commit; the next phase is the dirty-tree
error, not "grounding verifier failed". A second fixture commits; the verifier
prompt's SHA is that commit.

## 2. A stopped rebase is ignored

**Observed.** pr-fix ignored merge conflicts. The rebase stopped mid-way and
the verifier judged `HEAD` equal to `origin/main`.

**Expected.** A `git rebase` that stops with conflicts ends the run. The
verifier does not start. The message says the rebase stopped and names the
conflicted paths.

**Acceptance.**

- [ ] A fixture rebase that exits non-zero with unmerged paths does not invoke
      the verifier
- [ ] The run's error names those paths
- [ ] A clean rebase still reaches the verifier on the rebased `HEAD`

**Test idea.** Temp repo with one conflicting commit. Run the pr-fix rebase
step against a mock verifier and assert it is not spawned.

## 3. Conditional `test.skip` — already carded

**Observed.** The verifier's mechanical `\.skip(` rule has no exception for a
conditional target guard `test.skip(cond, 'reason')`, in use on a consumer
project since 2026-12-13.

**Expected.** [[verifier-waivers]] already requires this shape: the rule
applies to test files only, and `test.skip(<cond>, '<reason>')` whose
condition is already on the default branch passes. Do not add a second rule
on this card. The evidence note is on that card.

**Acceptance.**

- [x] No new skip matcher is added here; [[verifier-waivers]] stays the only
      acceptance

**Test idea.** The table in `plans/PLAN-verifier-waivers-skip-design.md`.

## 4. CHANGELOG required when the project batches it

**Observed.** The orch reviewer demands a CHANGELOG entry even when the
project batches those entries in the release PR (PR body section
`## Changelog`). [[cdamux-release-cadence]] is the cdamux release changelog,
not this review rule.

**Expected.** When the PR body has `## Changelog`, or the repo documents that
CHANGELOG edits land only on the release PR, a missing CHANGELOG hunk is not
a review failure. A repo whose convention is an entry on every PR still fails
without one.

**Acceptance.**

- [ ] A review fixture whose PR body contains `## Changelog` and whose diff
      does not touch a CHANGELOG file is not failed for a missing entry
- [ ] A fixture with no such section, and no documented batch convention,
      still fails when the entry is missing
- [ ] The rule lives in the reviewer prompt or its rubric, covered by a test
      that renders it

**Test idea.** Two PR-body fixtures. Assert the changelog finding is present
only on the second.

## 5. Denials that forced a round trip

**Observed.** Each command below was denied. Each denial needed an
orchestrator or maintainer hop.

| Command | Proposal |
| ------- | -------- |
| `foam-board.sh set-status <id> review` | [[worker-flow-parity]] already accepts `claim` and `set-status` on the resolved kit path. `review` is not a status (`in-review` is). Keep the allow, and reject an unknown status with the status list in the error. |
| `gh pr ready` | Allow `gh pr ready <n>` and `gh pr ready <n> --undo` only when that PR's head is the worker's own branch. Refuse another `--repo`. |
| `gh run view --log` / `gh run list` | `gh run view <id> --log` is already an acceptance line on [[worker-flow-parity]]. Confirm the rendered rule matches that line. Allow `gh run list` only with read flags (`--limit`, `--json`, `--status`, `--branch` of the worker's own branch). Refuse `gh run watch`, `gh run cancel`, `gh run rerun`. `gh run list` has no `--log` flag; do not allow a made-up form. |
| `gh pr edit <n>` | Do not widen. [[worker-readonly-allowlist]] already accepts only `gh pr edit <n> --body-file <file>`. |
| `pnpm add` | Keep refused. It changes the lockfile and can fetch. A project opts in with `[worker.projects] allow`. |
| `pnpm run test:parity:app` | Keep refused on the global list. Same opt-in, one exact script line. [[onboard-audit]] already names `pnpm run test:parity` as a per-project allow. |
| `git worktree add` | Keep refused. It writes a worktree. Read-only measurement is `git worktree list` (already on [[worker-readonly-allowlist]]). |
| `git branch` / `git reset --hard` | Keep `git reset --hard` refused. Allow `git branch` with no arguments (list). Refuse `-d`, `-D`, `-m`, `-M` and any other write flag. |

**Acceptance.**

- [ ] Allowed, one test each: `foam-board.sh set-status <id> <known status>`
      via the kit path; unknown status exits non-zero and the error lists the
      statuses; `gh pr ready <n>` when the head is the worker branch;
      `gh run view <id> --log`; `gh run list` in the closed read-only form;
      `git branch` with no arguments
- [ ] Still refused, one test each: `gh pr edit` without `--body-file`,
      `pnpm add`, `pnpm run <script>` with no project opt-in, `git worktree add`,
      `git reset --hard`, `git branch` with a write flag, `gh pr ready` for a
      PR whose head is another branch, `gh run cancel`
- [ ] An ADR-019 amendment covers only the newly allowed rows
- [ ] `bash scripts/verify.sh` green

**Test idea.** One allow and one refuse per row in the `cda-hook` push-guard
fixtures, same style as [[worker-readonly-allowlist]].

## 6. Double quotes expand backticks in `msg send`

**Observed.** Message text passed to `cdamux msg send` in double quotes was
shell-expanded by the orchestrator's own Bash call. Backticks disappeared.
Lost text twice.

**Expected.** The orchestrator skill and the worker prompt tell the sender to
use single quotes. `msg send` also accepts `--text-file <path>` and stores
those bytes with no shell expansion. The recommended example contains a
backtick so the failure mode is visible.

**Acceptance.**

- [ ] `cda-orchestrator` and the worker prompt template show single-quoted
      message text, including one backtick
- [ ] `--text-file` stores the file bytes as the message body; a body that
      contains a backtick command and `$HOME` is unchanged in the inbox record
- [ ] Those docs do not recommend a double-quoted body

**Test idea.** CLI test: write a temp file containing a backtick and `$HOME`,
`msg send --text-file`, read the inbox record, assert byte equality.

## 7. An empty `--prompt-file` is accepted

**Observed.** `cdamux worker spawn --prompt-file` with an empty file succeeds
and starts a worker. An orchestrator `sed` failure produced an empty spec
twice. `worker.rs` `read_to_string` treats an empty string as a prompt and
goes on to create the worktree (the read is the step just before that).

**Expected.** Spawn refuses an empty or whitespace-only prompt file, exit 1,
before a worktree or a tmux session exists. The error names the path and says
the file is empty.

**Acceptance.**

- [ ] An empty file exits 1, stderr contains `empty`, and no worktree is created
- [ ] A whitespace-only file does the same
- [ ] A file with one non-whitespace character still spawns

**Test idea.** Unit test on the prompt read: `""` and `"\n"` return the empty
error; a one-character file does not. Assert no session directory when the
read fails.

## 8. Nameless dormant workers stay in `worker ls --all`

**Observed.** After a kill, worker records with no name remain and show up in
`cdamux worker ls --all`.

**Expected.** A killed worker is reaped or absent from `--all`. A record that
never got a name is not listed as a blank row. `worker ls` without `--all`
still hides dormant records. A named dormant worker still appears under
`--all` ([[orch-cdamux-digest]] F4).

**Acceptance.**

- [ ] A dormant agent doc with an empty `name` does not produce a blank row in
      `worker ls --all` (omitted, or shown with its agent id and not as a live
      worker)
- [ ] A named dormant worker still appears only with `--all`
- [ ] Reap does not remove a live worker

**Test idea.** Extend `worker_ls_live_by_default_all_on_demand` with a dormant
doc whose `name` is `""`. Assert the printed lines have no empty first field.

## Out of scope

- Rewriting the skip rule ([[verifier-waivers]])
- Widening `gh pr edit` ([[worker-readonly-allowlist]])
- pr-fix tmux registration ([[orch-prfix-tmux]])
- Skipping verify on doc-only fixes ([[orch-verify-doc-only]])
