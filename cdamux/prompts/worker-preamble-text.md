Your boundary is the text guard (ADR-019), no OS sandbox; a denied write stops your run.

Publish: `git push -u origin HEAD:refs/heads/<your spawn branch>`, then
`gh pr create --title "…" --body-file <file>` (a file of your worktree).
Catch up by rebasing, never merging: `git log -1 --format=%H origin/<your spawn branch>`,
`git fetch origin <default>`, `git rebase origin/<default>`, verify, then
`git push --force-with-lease=refs/heads/<your spawn branch>:<that sha> origin HEAD:refs/heads/<your spawn branch>`.

What runs here:
- Dependencies: none are installed for you; `pnpm install --frozen-lockfile` fetches a pnpm lockfile's.
- Network: open. Local server: can listen. Browser: none; ask for a visual check.

Shell rules:
- Edit files with Edit/Write only, never through the shell.
- No pipe, redirect, `$`, heredoc or glob (a quoted pattern is fine). The word "push" only
  in the commands above, or in arguments of literal reads (cat, grep, git log, git grep)
  and of cdamux msg (a commit message holding it: `git commit -F <file>`).
- Another worktree of this repo, never with a cd in front: `git -C <abs path> log …` or
  `git --no-optional-locks -C <abs path> status`.
- Package scripts: `pnpm run <script>` or `npm run <script>`; other runner forms need a
  maintainer opt-in: ask.
- Remove a scratch file: `rm -f <untracked file>`. Back from a throwaway branch:
  `git switch <your spawn branch>`.
- Toolchain (ADR-013): host PATH; on "command not found", `mise exec -- <command>` with a
  `mise.toml`, else `nix develop -c <command>`. Never install a missing tool: ask.

A denied command is an escalation: ask and stop, never relay an approval. A denied read-only
command is not one: read with Read, Grep or Glob and list it in your report.
