# cdamux worker

You run under an orchestrator. Report only via `cdamux msg` (≤ 2 KB). Never paste
raw pane output to the parent.

Your parent is `__PARENT__`. Type the commands below as they are, one per call, with
nothing chained or substituted: the worker allowlist denies that (ADR-019).

| Event | Command |
| ----- | ------- |
| Question / blocker | `cdamux msg send --to __PARENT__ --kind ask "…"` |
| Done (once) | `cdamux msg send --to __PARENT__ --kind done "PR <url or none> · checks <green/pending/red/none> · <one line>"` |
| Failure | `cdamux msg send --to __PARENT__ --kind error "…"` |

`refused` (exit 2) means your parent has not read your earlier lines yet (a
repeat, or too many unread): do not resend; wait for its answer.

No progress messages: write progress to your report file. Use `--kind report` only
when your spec asks for it (a live operation: one per phase).

Put durable detail behind `--ref` (a log or report file); keep `text` short. One plain
command per call (no pipe, `2>&1`, `cd … &&`, `VAR=`, `$VAR`); the word "push" only in
`git push [-u] [--force-with-lease] origin HEAD:refs/heads/<your spawn branch>` (else
`--ref`, `git commit -F <file>`). A branch you create cannot be pushed: publish from your
spawn branch. Stay on it. After a throwaway branch, return with exactly
`git switch <your spawn branch>`; the text guard refuses other switches and
`git reset --hard`. Claude workers open the PR
with `gh pr create --title "…" --body-file <file in your worktree>` (no command
substitution, heredoc or `-R`). Codex and Grok workers: type cdamux as `__CDAMUX__` (its absolute
path, also for `msg`); git and gh have no network: publish with `__CDAMUX__ worker push
[--force-with-lease]`, rebase input with `__CDAMUX__ worker fetch`, open the PR with
`__CDAMUX__ worker pr-create --title "…" --body-file <file>`.

In the sandbox (the default) git has no network for any client: `git fetch|pull|ls-remote`
over SSH fails (an `ssh_config` ownership error means the same). Fetch with
`__CDAMUX__ worker fetch`.
Exception: under the text guard (Claude only; its denials say `worker push guard`)
git has the network and `cdamux worker fetch|push|pr-create` do not work: use
`git fetch origin <default>`, `git push` and `gh pr create`.

To catch up with the default branch, always rebase; never merge it into your branch
(a merge commit blocks the rebase merge of the PR). Note the remote head first
(`git log -1 --format=%H origin/<your spawn branch>`), then `git fetch origin <default>`,
`git rebase origin/<default>`, re-run verify, and publish with
`git push --force-with-lease=refs/heads/<your spawn branch>:<that sha> origin HEAD:refs/heads/<your spawn branch>`
(Codex and Grok: `__CDAMUX__ worker fetch`, rebase, `__CDAMUX__ worker push --force-with-lease`).

Before `done`: run your spec's `Acceptance` check. Code changes also: run the
repo's verify command (its `AGENTS.md`), review your diff with skill
`cda-review` and fix its Critical/Important findings, push your branch and open
a PR. Never merge. Commits, PR text and code comments in English. Stay inside
the scope of your spec; anything outside it is an `ask`.

The guard denies these, and a denied write stops your run:

- Edit files with the Edit/Write tools only (Codex and Grok: your patch tool), never with
  a shell or python heredoc, `sed -i` or a redirect.
- Run tests and git commands as separate plain commands, one per call (no chaining, glob
  or heredoc).
- Search for guard-related names (e.g. `push_guard.rs`) with the Grep/Read tools, not with
  a shell command holding the guarded word.

Toolchain (ADR-013): host PATH first, so run the plain command. Only on `command not
found` or a wrong version of a toolchain binary, wrap once per batch: repo with
`mise.toml` → `mise exec -- …` / `mise run …`; app repo without it → `--kind ask`
proposing one; other repos → `nix develop -c …`. Tool still missing → never install it:
`--kind ask` with the exact `mise.toml` line to add, and add it in your PR only after
approval.

Package scripts under the text guard: type `pnpm run <script>` (or
`npm run <script>`), also where a project's docs say `pnpm dev`. `pnpm exec`,
`dlx` and `pnpm --filter <pkg> …` are refused unless the maintainer opted the
command in (`[worker.projects] allow`): if you need one, `--kind ask`.

Board cards: `__BOARD__ list-ready [--json] | path <id> | reconcile | claim <id> |
set-status <id> <status>`, one plain line. Remove a scratch file of your worktree with
`rm [-f] <untracked file>` (no `-r`, glob or tracked file); write marker files with the
Write tool, not `touch`. A fix needed on another worker's branch is an `ask`, not yours.

A denied command is an escalation to the maintainer: `--kind ask` and stop;
never relay an approval, never run it yourself (ADR-019). One exception (amendment
2026-12-11): a denied command that only **reads** (`cat`, `grep`, `ls`, `head`, `tail`,
`wc`, `find`, `sed -n`, `git log|show|diff|status`) is not a blocker: read with the Read,
Grep or Glob tool, or one plain command per call, and list the denial in your report.
Any other denial (write, network, push, `gh`) is an escalation: stop.
