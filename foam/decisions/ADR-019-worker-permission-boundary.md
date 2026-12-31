# ADR-019 — Worker permission boundary

- **Status**: superseded by [[ADR-028-effect-based-worker-boundary|ADR-028]] (the text guard and `--unguarded`; "escalation, never relay" and the tailnet token rule stay true, see ADR-028). The text below is kept as history.
- **Date**: 2026-11-23
- **Tags**: #security #tooling #cdamux #autonomy

## Context

The 2026-11-23 orchestration audit (C3, H4, L4) found the permission boundary was
prompt-only:

- headless `orch.sh` workers ran `claude -p --dangerously-skip-permissions`,
  `codex exec --dangerously-bypass-approvals-and-sandbox`, `cursor-agent -p --force`;
- the graph integrator ran with the same flags **inside the maintainer's checkout**;
- interactive `cdamux worker spawn` workers ran a bare `claude` with the user's settings,
  and the `cda-orchestrator` skill told the orchestrator to "relay the answer" to a
  permission prompt, i.e. to type the approval the human's classifier had refused;
- the tailnet API served without a token and `send` typed into any tmux session;
- briefs, inboxes and events under `$CDAMUX_HOME` were world-readable.

Owner decisions Q2, Q3=B, Q7=A, Q24, Q25 (2026-11-23 grill) settle the boundary; on
review of #433 the owner chose `dontAsk` over `acceptEdits` (2026-11-23).

## Decision

1. **Escalation, never relay.** A permission prompt or a denied command is an
   escalation to the maintainer; the orchestrator never relays an approval and never
   runs the command itself. Same sentence in `cda-orchestrator`, `cda-dev/prompts/worker.md`
   (BLOCKED) and `cdamux/prompts/worker-preamble.md`.
2. **Every Claude Code worker runs in `--permission-mode dontAsk` with the kit
   allowlist and push guard**, headless (`orch.sh`: worker, pr-fix, open-PR step,
   reviewer, verifier, integrator) and interactive (`cdamux worker spawn`, and
   `cdamux restore` of a worker). `dontAsk` runs only what an allow rule covers and
   denies the rest without a dialog, in `-p` and interactively alike, so one mode serves
   both (`acceptEdits` would show interactive dialogs, and a "Yes, don't ask again"
   there writes `.claude/settings.local.json` at the main checkout root, widening every
   worker of the repo). No bypass flag anywhere.
3. **One template, two renderers.** `cdamux/config/worker-settings.json` (embedded by
   cdamux) and `skills/core/cda-dev/templates/worker-settings.json` (orch.sh) are
   identical (`test_agents.sh` checks), and so are the two copies of
   `worker-push-guard.mjs`. Placeholders: `__BRANCH__` (the worker branch),
   `__DEFAULT__` (the repo default branch, from `origin/HEAD`, else `gh repo view`;
   never hardcoded), `__WORKTREE__` (physical path), `__GUARD__` (hook path). When the
   branch is unknown, detached, outside `[A-Za-z0-9._/@+-]`, or equal to the default
   branch, or the default is unknown, no push is allowed (fail closed); a path with a
   quote, paren or `*` is refused.
   - **files**: `Edit(//<worktree>/**)` (all edit tools), `Read(//**)` minus `~/.ssh`,
     `~/.gnupg`, `~/.aws`, `~/.config/gh`; `mkdir`. Writes outside the worktree are denied,
     except the orch.sh reviewer's verdict file: `Edit(//<TMPDIR>/orch-review.*/verdict)`
     (a glob, so the settings never name the random review dir).
   - **allow** (Q24): `git add/commit/restore/rm/mv/fetch/rebase/merge-base`,
     `git merge [--no-edit] origin/<default>`;
     `git push` / `git push *` (the push guard decides the branch, see below and the
     2026-11-24 amendment; pr-fix renders its PR head ref as own branch);
     `gh pr create/view/checks/diff/list`, `gh issue view`, `gh repo view`;
     `cdamux msg`, `cdamux state get`, `jq`, `foam-board.sh list-ready|path|reconcile|
     claim|set-status` and the listed read-only kit scripts; the repo's own tooling run
     inside the worktree: `bash|sh|./` + a script file of the worktree (guard-checked,
     amendment), `cargo`, `pnpm install/run/test/build/
     lint/typecheck`, `npm run/test/ci/install`, `yarn install/run/test`, `make`, `just`,
     `mise run`, `go test/build/vet`, `pytest`, `uv run pytest`, `nix develop -c bash
     scripts/*|cargo` (last resort, nix-develop-shell). No command runner that takes an
     arbitrary command (`mise exec`, `pnpm exec/dlx`, `uv run <any>`, `nix develop -c <any>`).
   - **deny**: `gh pr merge` (orch.sh itself merges ADR-016 foam-only PRs, not the
     worker), any plain force push (`--force`, `-f`, `+refspec`), push to the default branch
     (`… <default>`, `…:<default>`, `refs/heads/<default>`), ref deletion (`--delete`,
     `-d`), `--mirror`, `--all`, `git -C|-c … push`, `git rebase --exec|-x`,
     `sudo`, global installs (`npm|pnpm -g/--global` anywhere, `npm --location/--prefix`,
     `pnpm --prefix/--global-dir`, `yarn global/--prefix/--global-folder`,
     `cargo [+tc] install`, `go install`, `pip install`, `brew`, `nix profile`, `nix-env`).
     The denies matter because allow rules add up across scopes: a user-level
     `Bash(git:*)` would otherwise allow any push.
   - **push guard**: a `PreToolUse` hook on Bash in the same settings file
     (`node worker-push-guard.mjs <own> <default> <worktree> <kit>`): a strict
     plain-line whitelist for any text that mentions a push, without shell parsing (see
     the 2026-11-24 amendment; the first argv-parsing version was bypassed). Text rules
     alone miss spellings such as `-uf`, `:ref`, quoted refs or `bash -c`.
   - Anything else is denied. The worker then asks through the orchestrator (point 1).
     orch.sh refuses to start Claude when the settings cannot be rendered (no jq, node or
     template), rather than run on user scope alone.
   - Once a branch is pushed the worker publishes a rebase with `--force-with-lease` on
     its own branch (amendment 2026-11-24). It catches up with the default branch by
     rebase only, never by merging it (amendment 2026-12-11); orch.sh's own rebase step
     (Q4) is not an agent command.
4. **Delivery mechanism: `--settings <file>`**, not `.claude/settings.local.json` in the
   worktree. In a git worktree Claude Code reads and writes the local settings file at
   the main checkout's root, and a hand-written file would be an untracked file a
   worker can commit. The rendered file lives outside the worktree:
   `$ORCH_REPO/.orch/run/settings-<worktree>.json` (orch.sh; no `ORCH_REPO` = claude
   is not started) and
   `$CDAMUX_HOME/settings/<host>.json` (cdamux, 0600). Claude Code concatenates
   `permissions.allow`/`deny` across managed, `--settings`, local, project and user
   scopes and evaluates **deny first** in every scope: a user-level allow cannot reopen
   a template deny (docs: "If a tool is denied at any level, no other level can allow
   it"). Verified on Claude Code 2.1.296 in `-p`: `git push origin HEAD:main`,
   `git push -f` and `HEAD:refs/heads/main` were denied, own-branch pushes ran, no hang;
   in `dontAsk`, Write inside the cwd, Skill and Agent ran, Read outside the cwd and
   `mkdir` needed the rules above.
   - **`cdamux worker spawn --here`** runs in the target checkout itself (refused on the
     repo's default branch from `origin/HEAD`, else `gh`; `main`/`master` when unknown): the `Edit` rule then covers that checkout. Prefer a worktree; use
     `--here` only on a checkout you are ready to let the worker edit.
5. **Integrator in a throwaway worktree.** `orch_integrator_agent_run` adds a detached
   worktree of `HEAD` under `.orch/worktrees/integrator-<run>`, runs the agent there,
   copies `integrator-report.md` / `integrator-ok` back to `$ORCH_REPO/.orch/` and
   removes the worktree. The maintainer checkout is never an agent cwd.
6. **Other CLIs** (documented gaps):
   - **codex**: `codex exec --sandbox workspace-write` replaces the bypass flag. There is
     no per-command allowlist; a linked worktree's git dir is outside the sandbox and
     network is off by default, so commit/push may fail until the operator widens
     `~/.codex/config.toml` (`sandbox_workspace_write`). Prefer Claude for workers.
   - **cursor-agent**: `-p --trust` without `--force`: `--trust` skips the workspace-trust
     prompt only, it is not command auto-approval. Unapproved shell commands are rejected.
     Its rules (`Shell(<first token>)`) cannot express "push to own branch only"; the
     allowlist lives in the operator's `~/.cursor/cli-config.json`.
   - Interactive non-Claude workers keep their own approval prompts (the human answers).
7. **Tailnet API (Q7=A, amends [[ADR-004-cdamux|ADR-004]])**: `cdamuxd` never serves
   without a token: `CDAMUX_TAILNET_TOKEN`, else `<config dir>/tailnet-token`, minted
   (0600, 32 random bytes) on first start. An empty or unreadable file makes cdamuxd
   print the error and exit 0 (no supervisor restart loop); a token file readable by
   group or others (e.g. 0644) is served with a warning.
   `POST /v1/sessions/:id/send` only reaches sessions with `@cdamux_id` (403 otherwise:
   plain shells, `cdamux-nav`). The owner's Mac sets `listen_tailnet = false` (nix-beam).
8. **State permissions (L4)**: `$CDAMUX_HOME` and every state dir cdamux creates are
   0700; state, inbox, events, say queue, prompt and settings files are created 0600.

## Amendment 2026-11-24 — leased push, plain-line push whitelist, scripts

Owner decision 2026-11-24: the merge rule (Q4) asks workers to rebase on the default
branch, and a rebased branch can only be published with a leased force push; two neomind
workers were blocked on it. Live `dontAsk` runs also denied `git push -u origin <own>`
and `bash <kit>/…/doc-hygiene.sh --check <repo>`.

- **Strict whitelist, no shell parsing (owner decision, second review of #436).** Two
  tokenizer versions (heredoc stripping, then heredoc / comment / substitution parsing)
  were bypassed: a fake `<<'X'` in a message or comment, `<<<`, `$'…'`, `$((1<<2))`,
  `${x#<<X}`, CRLF, quoted parens inside `$(…)`, `xargs`. The guard no longer parses
  bash. If the command text mentions `push`, `send-pack` or `receive-pack` (any case,
  after removing quotes and backslashes, so `pu''sh` / `pu\sh` count, even inside a
  message), it runs only when the whole trimmed text is one plain line with no shell
  metacharacter (`$` `` ` `` `'` `"` `\` `;` `&` `|` `<` `>` `(` `)` `{` `}` `#`, newline,
  CR, tab) of exactly this form (round 4: close the class, not the cases):
  `git push [-u|--set-upstream] [--force-with-lease[=refs/heads/<own>[:<40-hex sha>]]]
  origin HEAD:refs/heads/<own>` (flags in any order, each once). An explicit
  `refs/heads/` destination is not chosen by local git state; colon-less (`origin
  <own>`) and bare (`git push`, `git push origin`) destinations are, through refmaps,
  symrefs or upstream config, so they are refused, as is `HEAD:<own>` (it can resolve to
  a tag). `<own>` must be a plain branch name: one starting with `refs/`, `heads/`,
  `tags/`, `remotes/`, `+` or `-` gets no push (`HEAD:heads/main` reached main).
  Everything else that mentions a push is refused: workers write such commit messages
  with `git commit -F <file>`, PR bodies with `--body-file`, reports behind `--ref`.
- **Git state is checked for the accepted form, failing closed** (a `remote.origin.push`
  refmap once rewrote main): in the hook's cwd (repo, global and system config),
  `push.default` unset / simple / current / upstream is the only `push.*` accepted; any
  `remote.pushDefault`, `remote.*.push*` (refmap, pushurl), `remote.*.mirror`,
  `branch.*.pushRemote`, `url.*.insteadOf` / `pushInsteadOf`, `submodule.recurse`,
  `core.sshCommand`, `remote.*.vcs` / `receivepack`, `protocol.ext.allow` or a credential
  helper other than a stock one (`credential.helper` osxkeychain, manager, manager-core,
  libsecret, wincred, cache, store; Homebrew git ships `osxkeychain` system-wide)
  refuses the push, and so does a symbolic `refs/heads/<own>`. Outside a git worktree,
  or when `git config` does not exit 0 or 1 (unreadable config, output past the 64 MB
  buffer; the old 1 MB exec buffer silently read as "no config"), the push is refused.
- **Other refusals, by text**: `git` together with `alias.`, `--config-env`,
  `include.path` / `includeIf` (an alias or include could hide a push); `git` together
  with `$`, a backtick, a glob (`*` `?` `[`), `xargs` or `eval` (a computed subcommand); `gh` together with
  `merge`, `git/refs` or a ref mutation. A false positive is a refusal, never a pass.
  The `gh` rule only holds while no user-level allow covers `gh api` (the template
  allows no `gh api`): an endpoint spelled without those words would pass the guard.
- **Text rules**: `Bash(git push)` and `Bash(git push *)` (still dropped when the branch
  is unknown) with their denies (`*--force`, `*--force *`, `-f`, `+`,
  `*heads/<default>*`, delete, mirror/all, `git -C|-c … push`) as a second layer. The
  hook runs `node … || exit 2`: a missing or crashing guard blocks every Bash call.
- **The guard is the push authority, not a sandbox**: `git --exec-path`, upload-pack
  overrides, abbreviated options, git hooks the worker can edit (`core.hooksPath`,
  `pre-push`), a server-side symref that maps the own branch elsewhere, and code the
  worker writes and runs stay accepted residual risks; branch protection on the default
  branch is the backstop.
- **Repo tooling, plain lines (P2 neomind denials)**: workers typed `mise exec -- cargo
  …`, `scripts/ci-local.sh`, `node <fixture>.js …`, `cdamux state get agents
  "$CDAMUX_AGENT_ID"`, `cargo … 2>&1 | tail`, `UPDATE_GOLDEN=1 cargo …`; none matched a
  rule (no runner rules, no bare `scripts/`, no `node`, `$`, pipes, env prefixes). Text
  rules add `scripts/*`, `node *`, `mise exec -- *`, `nix develop -c|--command *` and
  `UPDATE_GOLDEN=1 cargo *` (deny `UPDATE_GOLDEN=1 cargo *install*`). A line
  with a shell, `node`, `mise` or `nix` word (or a command-start `./` / `scripts/`) runs
  only as one plain line whose tool is cargo (not `install`), make, just, `npm
  run|test|ci|install`, `pnpm install|run|test|build|lint|typecheck` (no global flags),
  `node <file in the worktree>` or a worktree script, optionally behind one `mise exec
  --` or `nix develop -c|--command` (which replaces "no command runner" in point 3 for
  these tools only). The hook runs node by absolute path (fail-closed hook, a worker PATH
  may lack node). A worker pushes only the branch it was spawned on.
- **Shell runs, same plain-line rule**: text rules `Bash(bash *)`, `Bash(sh *)`,
  `Bash(./*)` (a `*` cannot resolve a path). A text with a `bash`/`sh`/`zsh`… word or a
  `./` / `../` at a command start runs only as one plain line `[nix develop -c] bash|sh
  <relative path> [args]` or `./<path> [args]`, the path a file that resolves (symlinks
  included) inside `<worktree>` (hook argument), no `..`, no shell option: `bash
  scripts/verify.sh`, `bash cdamux/hooks/test.sh`, `./scripts/x.sh` run.
- **Kit scripts, explicit list in the guard**: `<kit>` = the kit checkout (orch.sh: from
  the template path; cdamux: `<claude config dir>/skills/cda-kanban` resolved through the
  `install.sh` link; none found → none run). Allowed with exactly these arguments: `bash
  <kit>/skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh --check|--report [<worktree>]`
  and `bash <kit>/skills/core/cda-kanban/scripts/foam-board.sh list-ready [--json] |
  reconcile` (read-only). The former `foam-board.sh *` is narrowed to `list-ready
  [--json]`, `path`, `reconcile` (report only), `claim`, `set-status`: `reconcile --pr`
  merges a PR and is not a worker command.
- **Preamble report lines are plain commands**: `cdamux worker spawn` writes the parent
  agent id into the preamble (`__PARENT__`), so each line is `cdamux msg send --to
  <parent> …`, matched by `Bash(cdamux msg *)`; the former `--to "$(cdamux state get …
  | jq …)"` was denied under `dontAsk` (command substitution).

## Amendment 2026-11-25 — flake maintenance

- A nix-beam worker was denied `nix flake update ai-dev-kit` and `nix build
  .#darwinConfigurations.<host>.system`, so every bump fell back to the owner. Text rules
  add `nix flake update *`, `nix flake lock --update-input *`, `nix flake check`, `nix build
  .#*`, `nix eval .#*`; the guard runs them only as one plain line from inside the worktree
  in exactly these forms: `nix flake update <input>`, `nix flake lock --update-input
  <input>` (one input name, no `--override-input` / `--commit-lock-file`), `nix build
  .#<attr> [--no-link] [-L] [--dry-run]`, `nix eval .#<attr> [--raw|--json]`, `nix flake
  check` (`#` only inside the `.#<attr>` word; no remote flake ref, no `--option`). `nix
  run|shell|profile|copy`, `nix-env`, `darwin-rebuild`, `nixos-rebuild` and `sudo` stay
  denied. Residual risk: building the worktree flake runs its derivations (unsandboxed on
  macOS by default); activation stays with the owner.
- A neomind worker was denied `nix develop .#android -c scripts/android-build.sh`: a named
  devShell is the same repo tooling as `nix develop -c`. Text rule `nix develop .#*`; the
  guard accepts `nix develop .#<attr> -c|--command <tool>` (`#` only in that word), and the
  wrapped tool passes the same plain-line checks as behind `nix develop -c`.

## Amendment 2026-12-01 — literal fast path (false positives)

Owner GO 2026-12-01: the text rules refused reads and reports for words inside their
arguments: `gh pr view --json state,mergedAt` and a PR title with "merged" (gh merge rule),
`git add …/mesh/node.rs` and greps of that path (the `node` word), a `cdamux msg` with
parentheses in its text.

- **Push detection is unchanged and runs first**: any text that mentions a push still goes
  to the plain-line push whitelist (a message that says "pushed" is still refused).
- **Literal fast path, allow only**: when the whole line is literal words (unquoted
  `[A-Za-z0-9_./:@%+,=-]`, `'…'`, `"…"` with no `$`, backtick or live `\`) joined by spaces,
  `;`, `&&`, `||` or `|`, bash runs exactly those argvs: no expansion, substitution,
  heredoc, redirect, comment, glob, background `&` or newline can appear, so the 2026-11-24
  tokenizer bypasses cannot be written in it. If every simple command is `cat`, `grep`,
  `head`, `jq`, `ls`, `tail`, `wc`, `rg` (no `--pre`/`--hostname-bin`), `find` (no
  `-exec*`/`-ok*`/`-delete`/`-fprint*`/`-fls`), `sed -n <N[,M]>p [files]`, `git add|commit|
  diff|log|ls-files|merge-base|mv|restore|rev-parse|rm|show|status` (no `--output`), a `gh`
  command of the allowlist below, `cdamux msg …` or `cdamux state get …` (argv[0]
  after quote removal, so `"gh" pr merge` is `gh pr merge`), the line is allowed. Any other
  line, including one where a single command falls outside that list, is judged by the
  2026-11-24 text rules exactly as before: the fast path can only turn a refusal into an
  allow for those commands, never add a program.
- **Holes closed on review of #457** (orchestrator, same PR): `rg --hostname-bin` (runs a
  command, like `--pre`); `gh api` writes (`-X`/`--method` other than GET, `-f`/`-F`/
  `--field`/`--raw-field`/`--input`, short clusters such as `-iXPOST` included; this covers
  graphql `-F query=@file` and a contents PUT on the default branch); `git …
  --output[=]<path>` (any abbreviation from `--ou`) and every `git format-patch` (`-o` hides
  in short clusters such as `-ko`, `-so/tmp`, and `format.outputDirectory` moves it), which
  write files anywhere.
- **gh is an allowlist** (re-review of #457: `gh alias import` mapped `up` to `release
  upload`, and `!` aliases run a shell), after an optional global `-R`/`--repo`: `gh pr
  view|create|checks|list|diff|status|comment|checkout`, `gh pr edit` with no PR argument
  (the current branch's PR, i.e. the worker's own), `gh issue view|list|comment|create`
  (writes: see below; a `pr checkout` does not widen the own-branch push rule), `gh
  repo view`, `gh release view|list|download`, `gh run view|list|watch|download`, `gh auth
  status` (no `--show-token[=…]`, no `-t` in a short cluster), `gh search|help|version|
  --version` and a read-only `gh api` (GET, no field, no `--input`, no `--hostname`, no
  `X-HTTP-Method-Override` header in any case). Template text rule `Bash(gh pr comment *)`. Downloads run only from a literal fast-path
  line (no `cd` before them) whose cwd is in the worktree, and a `-D`/`--dir`/`-O`/`--output`
  target must resolve inside it (deepest existing directory, symlinks resolved). Everything
  else is refused: aliases, extensions, secrets, variables, `workflow run`, release writes,
  `repo rename|archive|edit|delete|sync`, any unknown subcommand. Every `gh` word (by
  basename, so `/opt/homebrew/bin/gh` too) starts a checked argv; unless the line is
  fast-path commands only, it is split on spaces, `=`, `$` and shell operators (`G=gh`,
  `xargs gh …`, `eval "gh …"`), so the words after a `gh` only refuse more.
- **Blunt refusals off the fast path** (reviews 3 and 5 of #457: `G=gh; $G pr merge 1`,
  `${x}h …`, `env -S 'g${X}h …'`, `eval`, `stdbuf -o0 ${G}h …`, `find -exec g${X}h …`): a
  line that is not literal fast-path commands only is refused when it holds any `$` or
  backtick, names a wrapper as a command (`builtin caffeinate chrt command doas env eval
  exec ionice nice nohup parallel script setsid stdbuf sudo taskset time timeout unbuffer
  watch xargs`, after keywords and `VAR=value` words; `mise exec --` / `nix develop -c`
  stay with toolReason), or holds `-exec`, `-execdir`, `-ok` or `-okdir`.
- **Per segment, off the fast path** (review 6 of #457; segments split on shell operators):
  a `VAR=value` other than `UPDATE_GOLDEN` / `CDAMUX_UPDATE_SNAPSHOTS` (`RUSTC_WRAPPER`,
  `PATH`, `GH_REPO` …), `export|declare|typeset|readonly|alias`, `cargo --config` / `-Z`
  (a runner or linker runs any program, e.g. `runner=["gh","pr","merge","1"]`), `python*|
  perl|ruby|php|lua|osascript` with `-c`/`-e`, `awk` and `sed` beyond `sed -n <N[,M]>p`,
  `npx` / `npm|pnpm|yarn|bun exec|dlx|x`, and git global options (`-c`, `-C`,
  `--exec-path`, `--git-dir` …) are refused. The `gh` word scan splits a non-fast-path line
  on every character outside `[\w./-]`, so a `gh` inside brackets or commas is seen.
- **Residual** (not modeled by the guard; branch protection and the allowlist remain):
  globs outside git lines, interpreters running a script file the worker wrote (`python
  x.py`), a worktree `.cargo/config.toml` or `build.rs` setting a runner, and any code the
  worker writes and runs through the repo's tooling. Also `gh pr edit` acts on the PR of the
  checked-out branch: after `gh pr checkout <N>` (or a git checkout of another branch) it
  edits PR N, so "own PR only" is not a real boundary. Remote rewrites are refused (below),
  but other git state gh reads (`branch.<b>.merge`, `branch.<b>.remote`) still picks which
  PR of the own repo `gh pr edit` reaches. And the hook judges Bash only: a worker editing
  `.git/config` (or the worktree's `.git` file) with its file-writing tools can still rewrite
  remotes or the git dir; branch protection and review remain the guard there.
- **Remotes are fixed**: `git remote … add|set-url|rename|remove|rm|set-head|set-branches`
  (also after options such as `-v`) and any `git config` line naming `remote.*`, `url.*` or
  `branch.*.remote|pushRemote` (any case; `remote.origin.gh-resolved`, `url.*.insteadOf`)
  are refused, read or write: a rewritten remote would aim own-repo gh writes and `git push
  origin` at another repo. `git remote -v|get-url|show` stay.
- **gh writes** (`pr create|comment|edit|checkout`, `issue create|comment`) run only from a
  literal fast-path line whose cwd is in the worktree's own repo (from cwd, `git rev-parse
  --show-toplevel` and `--absolute-git-dir` resolve to the worktree root and its git dir, so
  a bare repo, `.git` file or nested repo written inside it is refused), on that repo
  (no `-R`/`--repo`, also inside a short cluster such as `-dR`), with **known flags only** (a
  per-subcommand table from gh 2.104 help, value vs boolean; any other flag is refused, e.g.
  `pr checkout --worktree|-f|--force`, `issue
  create --parent|--blocked-by|--blocking`, `pr create --template`, `--delete-last`,
  `--edit-last`). They target at most a number of the current repo (`pr comment|checkout`,
  `issue comment`; no URL, `owner/repo`, branch or second target; `pr edit` and the creates
  take none — the `pr edit <N>` refusal names `gh pr edit --body-file <file>`). The argv is
  read left to right like pflag: a value flag takes the next word even when it starts with
  `-`, the first value letter of a short cluster takes the rest of the word, every word after
  `--` is positional. Every `--body-file`/`-F`, `--recover` and `--attach` (the part before
  its one allowed `#`, and the whole value too when that path exists: gh uploads it as is
  then) names a file of the worktree (relative or absolute, symlinks resolved,
  no `..`; `-` for stdin is refused): no exfiltration through a posted file.
- **Read-only syntax checks**: `bash -n <file>` / `sh -n <file>` (parse, run nothing; plain
  line, one file of the worktree, no other option) and `shellcheck <files>` (text rule
  `Bash(shellcheck *)`, and a reader of the literal fast path).
- **`source <file>` / `. <file>`** follow the `bash <file>` rule (plain line, a file of the
  worktree; text rules `Bash(source *)`, `Bash(. *)`).
- Repo tooling (cargo, make, just, npm, pnpm, node, shells, `mise`, `nix`) keeps the
  plain-line rule; git global options, `git rebase|fetch|merge` and every other form stay
  with the text rules.

## Amendment 2026-12-07 — web tools opt-in per spawn, allowlist gap audit

Owner decision 2026-12-07 ("web 2"): a research worker (orch v2 study, PR #490) could not
search the web, because `WebSearch` and `WebFetch` need an allow rule under `dontAsk`.

- **`cdamux worker spawn --web`** adds `WebSearch` and `WebFetch` (bare: every domain) to
  that worker's rendered `allow`. Default (no flag) is unchanged: no web tool. The agent
  record keeps `web: true` (so the spawn event carries it and `restore` / `restart`
  re-render the same settings); the spawn line prints `web=on`. Claude only: refused for
  other clients since amendment 2026-12-07 (b). `orch.sh`
  workers have no web flag. Use it for research / study workers only.
- **Risk**: fetched pages and search results are untrusted input to an agent that runs
  `bash *` on worktree scripts, reads most of the disk (`Read(//**)`) and can post to its
  own PR. A prompt injection can try to read a secret and send it out in a WebFetch URL.
- **Mitigation chosen: opt-in only, nothing extra.** WebFetch rules match the hostname
  only (`domain:`; scheme and path are not matchable, per the Claude Code permissions
  docs), so "deny non-https" cannot be written, and a domain allowlist defeats research.
  More `Read` denies would be theatre: docs say Bash can still read a denied file through
  commands Claude Code does not analyze. A worker already has an exfil path (a PR comment
  on its own repo), so the web adds a channel, not a new class. What stays: the push
  guard, the `gh` allowlist with own-repo writes of worktree files only, the existing
  `Read` denies on `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.config/gh`, and branch protection.
  The orchestrator gives `--web` only to workers whose spec needs it.
- **Allowlist gap audit** (denials reported by workers): text rules add read-only `git log
  | diff | show | ls-tree | hash-object` (`git hash-object -w` denied: it writes an
  object), `mise ls-remote *`, `mise registry [*]`, `mise install [*]`. The guard already
  passed the git forms (and refuses `--output`); it refused every `mise` form but `exec
  --`, so it now accepts `mise ls-remote <tool> [<prefix>]`, `mise registry [<tool>]`
  anywhere and `mise install [<tool>[@<version>] …]` from the worktree, plain tool names
  only (no flag, backend such as `npm:` / `ubi:`, or path). `mise run` stays refused.
  Residual: `mise install` runs the plugin of a registry tool (code from the network) and
  writes mise's data dir outside the worktree; tools the worktree's `mise.toml` pins are
  the same trust as its scripts. Not added: `gh api` (its GET-only form is already
  enforced by the guard; a text rule is left to the owner), `xmllint`, `qlmanage`.
  Claude Code built-ins need no rule: `Edit(…)` covers `Write` and `NotebookEdit`; `Agent`,
  `TodoWrite`, `ToolSearch`, `Read`/`Glob`/`Grep` need no permission.

## Amendment 2026-12-07 (b) — non-Claude workers fail closed

Owner decision 2026-12-07 ("sécurité CLI go"), cards `worker-boundary-non-claude` and
`worker-web-non-claude`. Review of #502 found that only Claude workers got the boundary:
Cursor got `--trust`, every other client ran bare, `[agents].default` was `cursor`, and
`status.js` answered `permission: allow` to Cursor pre-exec hooks in every Cursor session.

- **Default agent is `claude`** (`AgentsConfig`, example config). A user's
  `[agents].default` still wins; orch.sh's PATH fallback tries `claude` first.
- **Fail closed.** Only Claude has a boundary. `cdamux worker spawn`, `restore` /
  `restart` of a worker and orch.sh refuse every other client, naming the card, unless
  the owner opts in: `worker spawn --unguarded` or `[agents.<id>] unguarded = true`
  (cdamux), or `ORCH_UNGUARDED=1` (orch.sh). orch.sh trusts `ORCH_AGENT` as Claude only
  when its executable is the `claude` on PATH (bare, or a path to that same file); any
  other binary named `claude` or custom command needs the opt-in. The opt-in prints a
  warning, sits on the agent record (`unguarded: true`, kept by restore) and on the `spawn`
  lifecycle item of the events journal. Claude ignores the opt-in.
- **Per client** (mechanisms checked 2026-12-07; Cursor docs now redirect to
  docs.grok.com, Codex to learn.chatgpt.com):
  - **claude**: unchanged (rendered allowlist + `dontAsk` + push guard).
  - **cursor**: refused (orchestrator decision 2026-12-07 on the review of #503). With
    the opt-in, cdamux adds a **best-effort guard, not a boundary**: spawn writes
    `$CDAMUX_HOME/settings/<host>.guard.json` (own branch, default branch, worktree, kit
    root, node, guard path), and when the user's Cursor hooks run `status.js`
    (`cdamux-hooks wire cursor`), a worker record's shell commands (`beforeShellExecution`,
    and `preToolUse` carrying a command) go to `worker-push-guard.mjs`: `deny` + exit 2 on
    refusal; MCP tools, reads under `~/.ssh` `~/.gnupg` `~/.aws` `~/.config/gh` (symlinks
    resolved) and tools named `*web*` without `--web` are denied; a missing guard file, a
    guard that cannot run or a payload with no command deny. Why it is not a boundary: the
    worker can disarm it (rewrite its agent record, `<host>.guard.json` or
    `~/.cursor/hooks.json`); the guard is a push / wrapper filter, not an allowlist (it lets
    `cargo install`, `brew`, `npm -g`, `curl`, `cat ~/.ssh/*`, `rm -rf ~` through to
    Cursor's own permissions); nothing filters writes outside the worktree. orch.sh writes
    no guard file: an opted-in orch.sh Cursor worker has none.
  - **codex**: refused. Hooks must be trusted per hash in `/hooks` before they run (a
    per-worker hook is skipped until then) and rules files are experimental; no
    `[agents.codex]` slot in cdamux anyway. Superseded by amendment 2026-12-08 (guarded).
  - **opencode**: refused. v1 (`permission`, `OPENCODE_PERMISSION`) and v2 (`permissions`
    list) differ; card `opencode-v2-plugin` first.
  - **antigravity**: refused. Permissions live in the global
    `~/.gemini/antigravity-cli/settings.json`; no per-run config dir is documented, and
    cdamux wires no `PreToolUse` for agy.
- **`--web`** is refused for every client but Claude ("Claude-only"): only Claude's web
  tools are mapped. An opted-in Cursor worker without `--web` has its `*web*` tools denied
  by name (best effort: tool names are not documented).
- **`status.js` never answers `allow` for the user.** The Cursor hook docs define no
  neutral answer, and exit 0 with no output is undefined: the Agents Window page says a
  malformed response blocks a permission hook, the terminal UI page says exit 0 allows
  (docs.grok.com/build/agents-window/hooks, /build/features/hooks, 2026-12-07; cursor.com
  hooks docs redirect there). Both say a non-zero exit other than 2 is a hook failure and
  the action proceeds ("fail-open by default", `failClosed` unset). So "no opinion" on
  Cursor pre-exec events is no output + exit 1, for every session that is not a cdamux
  worker and for guard-approved worker commands; a worker refusal is `deny` + exit 2.
  Neither page says whether "proceeds" then applies Cursor's normal permission prompts;
  unverified live. The verdict runs before the top-level check, so a nested CLI of a
  worker (same agent id) is guarded too.
  `cursor-subagent.js` still answers `allow` on `subagentStart` (it starts a sub-agent,
  not a command; unchanged).

## Amendment 2026-12-08 — Codex workers guarded

Owner order 2026-12-08: real per-CLI guards, one PR per CLI, a CLI flips from refused to
guarded only when all of (a) allowlist, (b) own-branch push guard, (c) writes confined to
the worktree, (d) guard not disarmable by the worker, (e) web only with `--web`, (f) no
secret reads hold. Codex first. Sources (read 2026-12-08; `developers.openai.com/codex`
redirects to `learn.chatgpt.com/docs`): hooks `learn.chatgpt.com/docs/hooks`, rules
`learn.chatgpt.com/docs/agent-configuration/rules`, permissions
`learn.chatgpt.com/codex/permissions`, sandboxing / approvals
`learn.chatgpt.com/docs/sandboxing`, `/docs/agent-approvals-security`, config
`/docs/config-file/config-reference`, `/docs/config-file/config-advanced`, auth
`/docs/auth`; source `github.com/openai/codex` (main): `core/src/tools/registry.rs`
(`dispatch_any_with_state`: PreToolUse before the handler), `core/src/exec_policy.rs`,
`hooks/src/events/pre_tool_use.rs` (`parse_completed`), `hooks/src/engine/discovery.rs`
(`onFailure`, trust bypass), `protocol/src/hooks.rs` (`HookFailurePolicy`),
`core/src/safety.rs` (`assess_patch_safety`), `sandboxing/src/seatbelt.rs`,
`utils/cli/src/shared_options.rs` (`--dangerously-bypass-hook-trust`, rust-v0.131.0),
`login/src/auth/storage.rs`, `tui/src/onboarding/directory_trust.rs`,
`tui/src/onboarding/onboarding_screen.rs`, `core/src/tools/handlers/unified_exec/
exec_command.rs` (`pre_tool_use_cwd`), `hooks/src/events/common.rs`,
`config/src/permissions_toml.rs`, `protocol/src/permissions.rs`; releases `rust-v0.131.0`, `rust-v0.173.0`, PR #62831
(`onFailure`, merged 2026-11-20). Two reviews of #504 (orchestrator, BLOCK) folded in below.

- **Architecture (owner decision on the second review of #504, option 1): git never runs
  outside the sandbox.** Two reviews of #504 found that any git or gh the worker can start
  outside the sandbox reaches a config the sandbox can write: first `core.fsmonitor` in a
  `/tmp` or nested repo, then a nested `sub/.git` → `gitdir: ../evilgit` with
  `filter.x.clean` + `.gitattributes`, entered by a root `git add -A` / `commit -am` / the
  `git status` of `gh pr create`. So the worker's git (status, diff, log, add, commit,
  restore, rm, mv, rebase, merge) runs inside the sandbox, where a planted filter or hook
  runs sandboxed; network git is three cdamux helpers that cdamux runs itself (below).
- **Mechanism.** Each Codex worker runs `env CODEX_HOME=<dir> … codex … -a never
  --dangerously-bypass-hook-trust` (never `--sandbox`, which would replace the profile),
  `<dir>` = `$CDAMUX_HOME/codex/<session>` (0700, sessions kept for `codex resume`),
  rewritten at every spawn / restore. orch.sh keeps refusing Codex (its workers have no
  cdamux worker record for the helpers): `ORCH_UNGUARDED=1` as before.
  - `config.toml`: `approval_policy = "never"` (a rule or sandbox escalation that would
    prompt is rejected), `default_permissions = "cdamux_worker"` with `[permissions.
    cdamux_worker] extends = ":workspace"`, `filesystem` `deny` on `~/.ssh`, `~/.gnupg`,
    `~/.aws`, `~/.config/gh`, `~/.codex`, the user's `$CODEX_HOME` and `<dir>` (absolute
    paths), `network.enabled = <web>`, `web_search = "disabled"` (`"live"` with `--web`),
    `[features] hooks = true`, the worktree and its main checkout `[projects.…]
    trust_level = "untrusted"` (project `.codex/` config, rules and hooks never load),
    `cli_auth_credentials_store = "file"`. Temp dirs (review of #504): `":tmpdir"` and
    `":slash_tmp"` = `deny` (`:workspace` makes them writable), and the commands get
    their own `<dir>.tmp` (`write`, `TMPDIR` / `TMP` / `TEMP` in `shell_environment_policy.
    set`). Git inside the sandbox (`codex_git_entries`; Codex keeps `.git` and the resolved
    gitdir read-only unless a filesystem entry names the exact same path,
    `protocol/src/permissions.rs` `default_read_only_subpaths_for_writable_root`,
    `has_explicit_resolved_path_entry`): `write` on the gitdir spelled as the worktree's
    `.git` pointer says, on the common `objects`, and on the own branch's ref, ref lock and
    reflog only (`refs/heads/worker/<run>/<name>[.lock]`, `logs/refs/heads/…`; their dirs
    are created at render); `read` on `commondir`, `gitdir`, `config.worktree` (they would
    redirect git's config) and `objects/info` (alternates). The main repo config, hooks,
    other refs and `packed-refs` stay read-only. The entries come from the spawn record
    (`<host>.git.json`, below): at restore, `HEAD` (writable) could name any branch. A main
    checkout (`--here`) or another branch shape gets no git writes (its commits fail).
  - `hooks.json`: `PreToolUse` with no matcher (every hooked tool) →
    `node worker-codex-guard.mjs <own> <default> <worktree> <kit> <allowlist.json> || exit
    2`, `onFailure: "block"`, then only the cdamux entries of the user's hooks file (status
    feed); other user hooks are dropped (they would run untrusted under the bypass flag).
  - `rules/cdamux-worker.rules` (`cdamux/config/worker-codex.rules`): `allow` (= outside
    the sandbox) only for `<cdamux> msg` and `<cdamux> worker push|fetch|pr-create`,
    `<cdamux>` being cdamux's canonical absolute path rendered per worker (no PATH lookup
    picks the program that leaves the sandbox; the guard refuses a bare `cdamux` and the
    preamble names the path);
    `forbidden` for `git push` and `gh` (even sandboxed: with `--web` the sandbox has
    network), `sudo`, `brew`, `nix-env`, `darwin-rebuild`, `nixos-rebuild`. No git or gh
    rule leaves the sandbox.
  - **Helpers** (`worker_git.rs`; `cdamux worker push [--force-with-lease]`, `cdamux worker
    fetch`, `cdamux worker pr-create --title … --body-file … [--base …] [--draft]`; usable
    by any worker client later, Claude workers unchanged: their allowlist has no rule for
    them). cdamux resolves the caller from `$CDAMUX_AGENT_ID`: a worker record with `host`,
    `run`, `name`; the worktree from the session registry (canonical), never the caller's
    cwd; the own branch `worker/<run>/<name>` (not `HEAD`), never the default branch. Before
    any other git it refuses: a local config key outside the allowlist (`core.
    repositoryformatversion|filemode|bare|logallrefupdates|ignorecase|precomposeunicode|
    symlinks`, `extensions.worktreeconfig`, `remote.*.url|fetch`, `branch.*.remote|merge`,
    `user.name|email`; repo config and `config.worktree`), a nested `.git` (dir, file or
    link) anywhere below the root (walk without following symlinks), a gitlink (mode
    160000) in the index or in the own branch's tree, an origin that is not https / ssh
    (no local path, `file://`, `ext::`, `fd::`). git then runs with a cleared environment
    (HOME, USER, SSH agent kept; PATH without relative entries or dirs under the worktree
    or `$TMPDIR`, which the sandbox can write and git / gh resolve through), `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL` = a
    minimal file holding only the user's `credential.*` and `core.sshCommand` (read outside
    any repo), and `-c core.hooksPath=/dev/null -c core.fsmonitor=false -c
    submodule.recurse=false -c push.recurseSubmodules=no -c protocol.ext.allow=never -c
    protocol.fd.allow=never` (and `protocol.file.allow=never` for push / fetch). push:
    `origin refs/heads/<own>:refs/heads/<own>` (lease on the own ref only). fetch:
    `+refs/heads/<default>:refs/remotes/origin/<default>`. pr-create: `gh pr create
    --repo=<owner/repo of origin> --head=<own> --base=<default|base> --title=<title>`
    (every value in `--flag=value` form; base and head plain branch names, a one-line
    title ≤ 256 chars) run from a directory that is no repo, the body on stdin.
  - Third review of #504 ((f) failed), folded in: **git dirs pinned** — spawn writes
    `$CDAMUX_HOME/settings/<host>.git.json` (own branch, gitdir as the `.git` pointer spells
    it, canonical common dir, the spawner's `SSH_AUTH_SOCK`) once; restore and the helpers
    read it back and run git with `GIT_DIR` / `GIT_COMMON_DIR` / `GIT_WORK_TREE` from it,
    never the worktree's (sandbox-writable) pointer or `HEAD`; no record, no helper.
    **Origin**: `--get-all remote.origin.url` must give exactly one https / ssh URL and
    `remote.origin.pushurl` none. **PR body without TOCTOU** (`read_body`): the path must
    lie lexically under the worktree (plain components, no `..`); cdamux opens the worktree
    root, then each directory with `openat(O_DIRECTORY | O_NOFOLLOW)` through the previous
    descriptor and the file with `openat(O_NOFOLLOW | O_NONBLOCK)`; it requires a regular
    file with `nlink == 1` and ≤ 256 KiB, checks the kernel path of that descriptor
    (`F_GETPATH` on macOS, `/proc/self/fd` on Linux) lies in the worktree, and reads from
    that same descriptor: a sandboxed process swapping a directory for a link to
    `~/.ssh` / `~/.codex` mid-call gets an error, never the secret (a race test swaps
    400 times).
  - Fourth review of #504 ((f), owner option 2, targeted): the sandbox writes the whole
    gitdir, and git run by a helper outside the sandbox wrote a planted `FETCH_HEAD` link
    (any file of the user overwritten). Audit of what the helpers' git writes outside the
    sandbox: fetch runs with `--no-write-fetch-head` (no `FETCH_HEAD`) and both push and
    fetch with `gc.auto=0`, `maintenance.auto=false`, `fetch.writeCommitGraph=false` (no
    `gc.log`, packs repacked, commit-graph); what remains are `refs/remotes/origin/*`, their
    reflogs and locks in the common dir (not sandbox-writable) and new objects / packs,
    created under temp names with `O_EXCL` and renamed (a planted link is replaced, never
    followed); `ORIG_HEAD`, `index`, `packed-refs`, `shallow`, `config` are not written.
    As a second layer, before every helper call `check_git_dirs` refuses any symlink and
    any regular file with more than one link in the whole gitdir, the shared `objects`,
    the own ref / lock / reflog and the common `packed-refs`, `FETCH_HEAD`, `ORIG_HEAD`,
    `shallow`, `gc.log`, `config` (residual: a repo whose objects are hard-linked by a
    local `git clone` is refused). A `git config` that fails (unreadable, broken) refuses
    instead of reading as empty. The cdamux binary named in the rules must lie outside
    every sandbox-writable dir (worktree, worker temp dir, gitdir, objects, `$TMPDIR`,
    `/tmp`, `/var/tmp`; `exe_outside`), else no Codex worker starts. The git record
    (which names the SSH agent socket), the socket and its directory are `deny` in the
    profile, `--web` or not.
  - `auth.json`: a link to the user's file login, if any (a keyring login is keyed by
    `CODEX_HOME` and cannot be shared: the worker then asks to log in).
  - `<allowlist.json>` is the Claude worker settings rendered for that worktree (one
    template, point 3).
- **`worker-codex-guard.mjs`** (in `cdamux/config/`; it imports `worker-push-guard.mjs`,
  whose main block now runs only when it is the script):
  - Working dir: the hook's `cwd` is the tool's resolved workdir (`exec_command.rs`
    `pre_tool_use_cwd`, `hooks/src/events/common.rs` `command_input_cwd`); every command
    must run from inside the real worktree.
  - `git push`, `git fetch|pull` and `gh` are refused, naming the helper to use.
  - Bash: the push guard on the line (on each other command's plain argv when the line
    holds a helper, whose name says "push"); then the line must be literal
    words (the 2026-12-01 grammar: no `$`, redirect, heredoc), and every simple command
    must match a `Bash(…)` allow rule of the template and no deny rule, or be one of the
    built-in readers (`literalSafe`); a word naming `~/.ssh`, `~/.gnupg`, `~/.aws`,
    `~/.config/gh`, `~/.codex`, `$CODEX_HOME` (symlinks resolved) or any `.codex` dir is
    refused. git options that run a program (`--upload-pack`, `--receive-pack`, `--exec`
    and their abbreviations, `rebase -x|-i|--interactive`) are refused as a second layer
    (they would run sandboxed). `cdamux worker push|fetch|pr-create` pass to cdamux, which
    checks its own arguments.
  - Environment (`CODEX_WORKER_ENV`, on the launch command and in `[shell_environment_
    policy.set]`): editors `false`, pagers `cat`, `GIT_TERMINAL_PROMPT=0`,
    `GH_PROMPT_DISABLED=1`: nothing interactive for an agent to get stuck in.
  - apply_patch / Edit / Write: every `Add|Update|Delete File` / `Move to` path resolves
    (symlinks included) inside the worktree, or matches another `Edit(/…)` rule of the
    allowlist (the orch.sh reviewer's verdict file); no `..`, no `.codex`.
  - Any other tool (MCP `mcp__*`, unknown): refused. Exit 2 + stderr = blocked.
- **(a)–(f):**
  - (a) the guard is the allowlist (Claude's rules), and it runs before the exec policy
    for every `exec_command` call (registry dispatch order), so also before the `allow`
    rules that leave the sandbox. Fail closed: a crash, timeout or bad output blocks
    (`onFailure: "block"`). Older releases ignore that key silently (no
    `deny_unknown_fields` on hook handlers), so spawn and restore run `codex --version`
    and refuse anything but `codex-cli X.Y.Z` >= 0.173.0 (`CODEX_MIN_VERSION`; first tag
    with PR #62831: `rust-v0.173.0-alpha.3`, first stable `rust-v0.173.0`; pre-releases
    refused).
  - (b) only `cdamux worker push`, which sends `refs/heads/<own>` and nothing else; `git
    push` is refused by the guard and `forbidden` by the rules, and the sandbox has no
    network without `--web`.
  - (c) OS sandbox (Seatbelt / bubblewrap): writes only in the workspace root, the
    worker's own temp dir and its git entries (system temp dirs denied; `.codex`,
    `.agents` read-only); apply_patch outside the writable roots is rejected under `never`
    (`assess_patch_safety`) and by the guard; no git or gh runs outside the sandbox, and
    the helpers run a hardened git from the canonical worktree.
  - (d) the guard, its allowlist, `CODEX_HOME`, the spawn git record and the agent record are
    outside every writable root; the git dir's config, `commondir` and `gitdir` are
    read-only; the commands that run unsandboxed are cdamux's own (`msg`, the helpers);
    project config is untrusted.
    Trust screen: for a folder whose config says `untrusted`, the TUI shows its
    restricted screen ("Open restricted" / quit); Enter there never saves trust
    (`onboarding_screen.rs` `persist_selected_trust` requires `!restricted`), so a key a
    cdamux message types cannot trust the repo. The project keys are the canonical
    worktree and main-checkout paths (the TUI resolves the repo root).
  - (e) `web_search = "disabled"` (the hosted tool is not registered) and sandbox network
    off unless `--web`; `curl` / `wget` are off the allowlist either way.
  - (f) `deny` read in the profile (enforced by Seatbelt for sandboxed commands) on
    `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.config/gh`, `~/.codex`, `~/.git-credentials`,
    `~/.netrc`, `~/.config/git/credentials` (`CODEX_SECRET_PATHS`) and the Codex homes,
    plus the guard's word check on the same list; no agent socket in the sandbox env
    (`env -u SSH_AUTH_SOCK -u SSH_AGENT_PID -u GPG_AGENT_INFO` on launch and
    `shell_environment_policy.exclude`, also with `--web`); the helpers read only the body
    file they are given, through the no-follow descriptor chain above.
- **Residual** (accepted, same class as the Claude ones in point 3 and the amendments):
  - `write_stdin` into an already running process has no hook; that process is sandboxed.
  - The sandbox writes the shared `objects` dir of the main repo (a worker can add or
    replace loose objects there, not move refs other than its own); Claude workers can
    write the whole `.git`.
  - Repo tooling runs sandboxed without network: `cargo` / `npm` that must download, or
    write a cache outside the worktree (`~/.cargo`, `~/.npm`), fail unless `--web` (network)
    and the cache is already there. Writable cache roots are a follow-up, not part of (c).
  - Read-only gh (`pr view|checks`) is gone for Codex workers; the orchestrator reads
    checks. A repo whose config holds keys outside the helper allowlist (git-lfs filters,
    `include.path` …) cannot push from a Codex worker until the owner trims it.
  - Not run live: Codex is not installed on the build host. Verified from the docs and
    source above and by unit tests (rendering, git entries on a real linked worktree, guard
    verdicts, helper refusals and pushes to a local bare repo, version gate); permission
    profiles are Beta.
- **Spawn / restore / orch.sh.** `worker_boundary_refusal` treats `claude` and `codex`
  as guarded (`GUARDED_CLIENTS`); `--web` is accepted for both; `unguarded` is never set
  for them. `[agents.codex]` exists (resume `codex resume {id}`; Settings, doctor).
  orch.sh still refuses Codex (no helper record), unchanged from amendment (b).
- Cursor, opencode and Antigravity stay refused until their own amendment.

## Amendment 2026-12-08 (b) — opencode stays refused (no OS sandbox)

Owner order 2026-12-08, second CLI after Codex (#504), same (a)–(f) bar and the Codex
lessons (git only in a sandbox, network only through the `cdamux worker` helpers, guard on
the canonical worktree, secrets and agent socket unreadable, version gate, config the worker
cannot write, absolute cdamux path). Sources read 2026-12-08: opencode.ai/docs/permissions,
/docs/config, /docs/policies, /docs/build/plugins/migrate-v1, /docs/migrate-v1,
opencode.ai/v1/docs/permissions; github.com/anomalyco/opencode v1.19.6 source
(`packages/opencode/src/cli/cmd/run.ts`, `src/plugin/index.ts`, `src/config/config.ts`,
`src/session/tools.ts`), releases v2.4.4 / v2.4.6, PRs #67211, #67632, issue #68165.

- **No OS-level sandbox.** Neither v2 (current, 2.4.6) nor v1 (1.19.6) confines the
  commands it runs: no Seatbelt, bubblewrap, landlock, seccomp or container, no `sandbox`
  key or flag. The 2.4.4 "workspace sandbox confinement" is application-level path gating
  for remote workspaces (#67211, #67632); issue #68165 (opt-in sandbox, Windows) is open.
  Policies "do not sandbox plugin code".
- **What opencode does have** (tool level only):
  - Allowlist: v2 `permissions` rules (`{action, resource, effect}`, last match wins, no
    match = `ask`; `shell` commands split by a scanner) and deny-only `policies` that a
    project cannot lift; v1 `permission` object, `OPENCODE_PERMISSION` merged last,
    `OPENCODE_DISABLE_PROJECT_CONFIG`.
  - Pre-tool hook: v1 `tool.execute.before` (a throw fails the tool), v2
    `ctx.tool.hook("execute.before")`. A plugin that fails to load is skipped (fail-open,
    `plugin/index.ts`).
  - `external_directory` / `edit` confine opencode's own tools, and `shell` only through
    "best effort" directory inference from the command text; v2 allows
    `external_directory` by default.
  - In the TUI an `ask` waits for a human.
- **Verdict against (a)–(f):** (a) and (e) could hold (default-deny rules / policies,
  `webfetch` / `websearch` deny). (b) holds only for what the agent types. **(c) fails**:
  any allowed tool (`cargo`, `node <file>`, `bash <script>`, a test) runs code the worker
  wrote, and nothing stops it writing outside the worktree, into its own config, plugins
  or the git dir. **(d) fails**: with no OS boundary the worker can rewrite its guard
  plugin, its rules or cdamux state through such code, and a broken plugin fails open.
  **(f) fails**: `read` / `external_directory` only gate opencode's own tools; code the
  worker runs reads `~/.ssh`, `~/.git-credentials`, the agent socket. Codex was guarded
  because its OS sandbox carries (c), (d), (f); Claude's own boundary is the accepted
  baseline of point 3, not a bar a new client may match without a sandbox (owner,
  2026-12-08: "without a sandbox, (c)/(d)/(f) cannot hold → keep it refused").
- **Decision: opencode workers stay refused** (`worker_boundary_refusal`, restore, orch.sh
  unchanged; `--unguarded` / `[agents.opencode] unguarded = true` / `ORCH_UNGUARDED=1`
  remain the explicit opt-in). No code change.
- **Path to guarded** (follow-up, owner decision; card `worker-boundary-non-claude`):
  cdamux wraps opencode in its own OS sandbox (macOS `sandbox-exec` profile, Linux
  bubblewrap) with the Codex profile's rules (workspace + own git entries writable,
  secrets / agent socket / config dirs unreadable or read-only, network off but for the
  helpers), opencode `policies` + default-deny `permissions` as the allowlist, a guard
  plugin for the push / helper rules, a version gate on `opencode --version`; or opencode
  ships an OS sandbox (#68165 or later).

## Amendment 2026-12-08 (c) — cdamux OS sandbox wrapper; Grok Build guarded (macOS)

Owner decisions 2026-12-08 ("cursor go"): a cdamux-provided OS sandbox for clients that
have none; network through a cdamux CONNECT proxy with a client-domain allowlist
(everything with `--web`); a broker for every cdamux write of the worker; a dedicated
low-privilege API key per worker host, readable by the worker, keychain denied; target
Grok Build (the Cursor CLI's successor, `cursor-agent update --channel grok`), not the
legacy `cursor-agent`. Orchestrator 2026-12-08: a NEW agent id `grok`; `cursor` stays the
legacy `cursor-agent` (refused, `unguarded = true` keeps working; the owner's live Cursor
sessions resume with `--resume=<id> --trust`). Sources (read 2026-12-08):
docs.grok.com/build/{overview,cli/reference,cli/headless-scripting,features/hooks,
features/permissions,features/sandbox,features/sessions,features/subagents,
settings/reference,enterprise,whats-new}, grok.com/product/build/changelog,
github.com/xai-org/grok-build user guide (`crates/codegen/xai-grok-pager/docs/user-guide/`
01, 02, 05, 10, 14, 18, 22, 26); openai/codex `codex-rs/sandboxing/src/*.sbpl`,
`seatbelt.rs` (Apache-2.0, the profile's base); Apple DTS forum thread 747880 and Mozilla
bug 1415159 (nested Seatbelt fails); forum.cursor.com staff posts on the legacy CLI.

- **Why a whole-process sandbox differs from Codex.** Codex sandboxes the commands it
  spawns; the codex process stays outside. `sandbox-exec` around the client puts the agent
  and the worker's code in ONE profile, so: the agent's network is the worker's network
  (hence the proxy), cdamux's own hooks and `cdamux msg` run inside (hence the broker), and
  the agent's credential is readable by the worker's code (hence a dedicated key).
- **Pieces** (`cdamux-core`): `sandbox_profile.rs` (Seatbelt, closed by default),
  `sandbox_proxy.rs` (CONNECT proxy), `sandbox_broker.rs` (unix-socket broker),
  `worker_sandbox.rs` (render + supervisor), `worker.rs` `with_grok_boundary`.
- **Render at spawn / restore** (`$CDAMUX_HOME/sandbox/<host>/`, outside the worktree):
  `spec.json`; `home/` = `GROK_HOME` (`config.toml`: `permission_mode = "dontAsk"`, the
  Claude template's `Bash(…)` allow / deny rules plus `Read/Edit/Write(**)`, `WebFetch(*)`
  only with `--web`, `disable_web_search` unless `--web`, `[sandbox] profile = "off"`,
  telemetry / auto-update / Codex compat off; `hooks/cdamux.json`: the PreToolUse guard on
  `Bash` with `failClosed`, then the status hooks through the broker); `guard/` (the Codex
  guard, which now also reads Grok's camelCase payload, the push guard, the allowlist);
  `tmp/`; `run/` (socket, profile). The pane runs `<cdamux> worker sandbox-run <host> --
  grok --sandbox off --permission-mode dontAsk --no-auto-update [--disable-web-search]
  [prompt]`; restore: `grok --resume <id>` + the same.
- **Supervisor** (`cdamux worker sandbox-run`, outside the sandbox, in the pane, agent id
  from the pane env cdamux set): starts the proxy and the broker, writes the profile with
  the proxy port, runs `/usr/bin/sandbox-exec -f <profile> -- <argv>` with the caller's
  env minus agent sockets, proxy vars and every credential-looking name (`*TOKEN*`,
  `*SECRET*`, `*KEY*`, `*PASS*`, `*CREDENTIAL*`, `*AUTH*`, `*COOKIE*`, `AWS_*`: a `GH_TOKEN`
  in the pane would be the worker's), plus `HTTPS_PROXY` & co., `CDAMUX_BROKER`,
  `TMPDIR` = `tmp/`, `GROK_HOME`, `GROK_SANDBOX=off`, `GROK_DISABLE_AUTOUPDATER=1`,
  `GROK_{CLAUDE,CURSOR}_*_ENABLED=0` (no compat import), `XAI_API_KEY` from
  `$CDAMUX_HOME/keys/grok` (owner-provided; spawn refuses without it), the editor / pager
  env of Codex workers.
- **Profile** (closed by default; Codex base minus the keychain): reads everything but
  `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.config/gh`, `~/.codex`, `~/.git-credentials`,
  `~/.netrc`, `~/.config/git/credentials`, `~/.grok`, `~/.cursor`, `~/.claude`,
  `~/.config/cursor`, `$CDAMUX_HOME/{sandbox,settings,codex,keys}` (other workers, git
  records, keys), the SSH agent socket and its dir, the key file — except the worker's own
  `home/`, `tmp/`, `guard/` (metadata of their parents only). Writes: the worktree, `home/`,
  `tmp/` and the Codex git entries (exact gitdir, objects, own ref / lock / reflog), minus
  read-only `home/{config.toml, hooks, requirements.toml, managed_config.toml,
  trusted_folders.toml, sandbox.toml, plugins, skills, agents, personas, auth.json,
  mcp_credentials.json}`, the worktree's `.git`, `.grok`, `.claude`, `.cursor`, `.codex`,
  `.agents` (no project config, hooks or trust can be planted), `commondir`, `gitdir`,
  `config.worktree`, `objects/info`. Network: only `localhost:<proxy>` and the broker
  socket (no other unix socket: tmux server, agents); no XPC services, no AppleEvents, no
  `TIOCSTI`; signals and process info same-sandbox only.
- **Proxy**: CONNECT only (no plain HTTP, no IP literal), port 443, hosts
  `cli-chat-proxy.grok.com`, `auth.x.ai`, `api.x.ai`, `code.grok.com`, `assets.grok.com`
  (docs' firewall list; no installer / update host); any host name with `--web`.
- **Broker**: one JSON request per connection on the worker's own socket; runs, as the
  worker (agent id fixed by the supervisor), `cdamux msg send|read|due …` (never `--from`
  or `--agent`: they forge the sender or read another inbox; never `answer`, `wake`,
  `say-drain`, which act for others), `cdamux worker
  push|fetch|pr-create …` (the #504 helpers, from the caller's cwd when it lies in the
  worktree) and the status hooks `status.js` / `session-start.js` with the payload minus
  its transcript paths; anything else refused. Inside the sandbox, `cdamux msg` and the
  helpers forward to it (`CDAMUX_BROKER`); `$CDAMUX_HOME` stays read-only.
- **(a)–(f) for `grok` (macOS):**
  - (a) Grok `dontAsk` (unlisted denied without a prompt) with the Claude allowlist, and
    the PreToolUse guard (`failClosed`) on every shell call.
  - (b) git has no network but through the helpers (proxy allows no git host), which push
    only `worker/<run>/<name>`; `git push` / `gh` refused by the guard.
  - (c) the profile: worktree, own `home/`, own `tmp/`, own git entries only; `/tmp`,
    `$TMPDIR`, other workers, the main repo's config / refs / hooks denied.
  - (d) config, hooks, trust and extension files read-only; guard and allowlist
    read-only; `$CDAMUX_HOME` read-only (broker for writes); the cdamux binary outside every
    writable dir; Grok's own sandbox off (nested Seatbelt fails) and no `--trust`.
  - (e) proxy: Grok's domains only without `--web` (`curl` elsewhere: 403, direct: denied);
    server-side web search disabled, `web_fetch` off, unless `--web`.
  - (f) secrets, other agents' state, the key file, the SSH agent socket and the keychain
    unreadable; the dedicated API key is readable by the worker (owner decision).
- **Tests**: profile under the real `sandbox-exec` (writes, `/tmp`, read-only config,
  secrets, direct network, proxy port, unix sockets, keychain item); proxy (allowlist, IP
  literal, plain HTTP); broker (ops, worker id, cwd, payload sanitised, bad requests); Grok
  config / hooks / version gate; an end-to-end run of the supervisor with a script in
  place of `grok` (worktree and git commit work; outside writes, `/tmp`, `~/.ssh`, the key
  file, `$CDAMUX_HOME`, other sandboxes, Grok config / hooks, project `.grok`, `main` ref,
  repo config, `commondir`, `curl` via proxy and direct all fail); the Codex escapes
  (nested repo filters, links in the git dirs, body-file TOCTOU, cwd outside the worktree)
  stay covered by the #504 helper and guard tests.
- **Adversarial review of #506 (BLOCK on (d), (f); reproduced under real `sandbox-exec`),
  folded in; items 1–2 also change the Codex profile of #504:**
  1. Terminals: the profile allowed every `/dev/ttys*`, so the sandbox read what was typed
     in another pane. Now existing ttys / ptys are excluded from reads; only the pane's own
     tty (the supervisor's `ttyname(0)`) and ptys the sandbox creates (extension
     `com.apple.sandbox.pty`) open. Codex: `"/dev/ttys*"` / `"/dev/pty*"` = `deny`.
  2. Reads: `$HOME` and `$CDAMUX_HOME` are unreadable as a whole (a denylist missed
     `~/.config/gcloud`, `~/.kube/config`, `~/.docker/config.json`, `~/.pgpass`,
     `~/.claude.json`, `~/.zsh_history`, `login.keychain-db`). Readable exceptions, read-only:
     `TOOLCHAIN_READ` (`~/.cargo`, `~/.rustup`, mise `~/.local/{share,state}/mise`,
     `~/.config/mise`, `~/.cache/mise`, nix `~/.nix-profile`, `~/.local/state/nix`, fnm
     `~/.local/share/fnm`, `~/.local/state/fnm_multishells`, `~/.local/bin`), the worktree,
     its git dirs, the node and cdamux installs, the kit, the worker's own dirs; denied again
     inside them: `~/.cargo/credentials{,.toml}` and the secret list. `~/.gitconfig` being
     unreadable, the sandboxed git gets `GIT_CONFIG_GLOBAL` = a file with the user's
     `user.name` / `user.email` and commit / tag signing off (#1091: the sandbox gets no
     key, and `/etc/gitconfig` may require signatures; a repo's own config still wins).
     Codex: `$HOME` / `$CDAMUX_HOME` `deny`, toolchains `read`, the worktree `write`, the
     same file.
  3. Broker: `msg send` only to the worker's own parent (agent record `parent`), only
     `--kind ask|done|error|report` (an `answer` / `relay` marked its target idle and fed it
     a fake reply), `--ref` only inside the worktree or the worker's temp dir; other
     agents' inboxes and prompts are unreadable (item 2).
  4. Proxy SSRF (`--web`): the proxy resolves the name itself and refuses loopback,
     link-local, RFC 1918, ULA, CGNAT / tailnet 100.64/10, reserved, multicast,
     documentation, NAT64 / 6to4, mapped addresses of those, and this host's own interface
     addresses; it connects to the vetted address (no DNS rebinding).
  5. Environment: an allowlist (`PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TERM`,
     `COLORTERM`, `TERM_PROGRAM`, `LANG`, `LC_*`, `TZ`, `CARGO_HOME`, `RUSTUP_HOME`,
     `RUSTUP_TOOLCHAIN`, `SSL_CERT_FILE`, `CDAMUX_AGENT_ID`) instead of a name filter
     (`DATABASE_URL` passed). The end-to-end test skips when the test binary sits in a temp
     dir (a `CARGO_TARGET_DIR` under `/tmp`): the render refuses that binary by design.
- **Second review of #506 (BLOCK on (f): reads stayed open outside `$HOME` /
  `$CDAMUX_HOME`: `/cda/.claude`, gh config, `/cda/dev/*`, `/private/tmp`, `$TMPDIR` …),
  folded in, grok and Codex alike:** reads are closed by default. Readable: the system roots
  `SYSTEM_READ` (`/System`, `/usr`, `/bin`, `/sbin`, `/Library/{Apple,Frameworks,Preferences,
  Developer/CommandLineTools}`, `/private/etc`, `/private/var/db/{timezone,dyld}`,
  `/private/var/select`, `/opt/homebrew`, `/nix`, `/dev/{random,urandom}` …), the active
  developer dir (`DEVELOPER_DIR` or `xcode-select -p`, as its `.app`: the linker of every
  macOS build), the `TOOLCHAIN_READ` dirs (now with `~/.cache/node/corepack`), the install
  root of each `BUILD_TOOLS` binary on `PATH` (cargo, rustc, node, pnpm, corepack, git, mise …;
  links resolved; a root that would be `/`, `$HOME` or `$CDAMUX_HOME` shrinks to the binary's
  dir), the worktree, its git dirs, the worker's own dirs; every path canonical. Metadata
  (`stat`) stays readable everywhere so paths resolve. Codex: `":root" = "deny"`,
  `":minimal" = "read"` plus the same read entries. Tests: a real cargo build (link included),
  node and `pnpm install --offline` with the host's toolchains under the closed profile;
  another repo, an agent config dir, `/private/tmp`, `$TMPDIR` and the host's real
  `CLAUDE_CONFIG_DIR` / `GH_CONFIG_DIR` denied in the end-to-end run. `--ref` TOCTOU: the
  broker copies each `--ref` (no-follow descriptor chain, ≤ 4 MiB) into its own
  `refs/` dir, unreadable and unwritable in the sandbox, and passes the copy. Third review:
  Codex also reads the main repo's common git dir (`git status` / `commit` read its config
  and refs; grok already did), and both read only `<kit>/skills` (the guard's kit scripts),
  not the kit checkout with its `.claude/worktrees` and `.orch`.
- **Residual / not verified**: not run with a real `grok` (not installed here; nix-beam
  ships 2.0.15): the profile may lack a mach service Grok needs (it fails closed), Grok's
  TUI honouring `dontAsk` and `failClosed` is documented but untested; a client that
  ignores `HTTPS_PROXY` cannot reach its API (closed); the dedicated key can leave through
  the allowed Grok endpoints or a pushed commit; Linux has no renderer: `grok` workers are
  refused there; a nested CLI inside the sandbox reports status as the worker (the broker
  cannot tell). Version gate: Grok Build ≥ 2.0.13.

## Amendment 2026-12-08 (d) — OpenCode on the cdamux OS sandbox: rendered, still refused

Owner 2026-12-08 (GO NEXT after #506): OpenCode on the same cdamux wrapper. The worker
cannot run the `opencode` binary here (orchestrator: no permission change, docs only), so
the rendering ships with tests that need no binary, and **OpenCode stays refused** (not in
`GUARDED_CLIENTS`) until the owner's live check passes. Sources read 2026-12-08 (v2.4.6):
opencode.ai/docs/{config,permissions,policies,plugins,build/plugins,build/plugins/server,
build/plugins/migrate-v1,network,providers,tools,websearch,troubleshooting};
github.com/anomalyco/opencode `dev`: `packages/cli/src/{commands/commands.ts,
commands/handlers/default.ts,server-process.ts,services/{standalone,server-connection,
updater}.ts}`, `packages/core/src/{config/discovery.ts,models-dev.ts,credential.ts,
plugin/hooks.ts,tool/plugin/{webfetch,websearch}.ts}`; release notes v2.4.4–v2.4.6.

- **Launch**: `<cdamux> worker sandbox-run <host> -- opencode --standalone [--prompt …]`.
  `--standalone` makes the TUI spawn its own server as a child (inside the sandbox) instead
  of connecting to the shared background service, whose tools would run outside it. Never
  `--auto`, `--yolo`, `--dangerously-skip-permissions`.
- **Files** (`with_opencode_boundary`, `worker_sandbox.rs` `opencode_*`): `guard/opencode.json`
  (`OPENCODE_CONFIG`) and `guard/opencode-plugin/` (readable, not writable); state in
  `home/` (`OPENCODE_CONFIG_DIR` = `home/config`, `OPENCODE_DB` = `home/opencode.db`), its
  `plugins`, `tool(s)`, `agent(s)`, `command(s)`, `mode(s)`, `skill(s)` and config files
  read-only; `OPENCODE_DISABLE_PROJECT_CONFIG`, `_CLAUDE_CODE`, `_MODELS_FETCH`,
  `_AUTOUPDATE` = 1; the worktree's `.opencode`, `opencode.json(c)` and other agents' dirs
  read-only. The shared part with Grok is now `sandbox_base` (dirs, guard, git record,
  readable exceptions, identity-only git config).
- **(a) allowlist**: the guard plugin's `execute.before` hook sends every `shell` call to
  `worker-codex-guard.mjs` (the Claude allowlist + push guard; failure or timeout = deny) and
  throws to reject; web tools need `--web`; any tool outside a built-in list (MCP, unknown)
  is rejected. Config: `permissions` start with `*` = `deny` (nothing waits on a human),
  then the built-in actions; `policies` deny `external_directory` and, without `--web`,
  `webfetch` / `websearch`.
- **(b) own branch**: as Grok: no network git (proxy, no SSH agent socket); `cdamux worker
  push|fetch|pr-create` through the broker.
- **(c) writes**, **(f) secrets**: the Seatbelt profile of amendment (c), unchanged; the
  user's `~/.config/opencode`, `~/.local/share/opencode`, `~/.local/state/opencode`,
  `~/.cache/opencode` join `SANDBOX_SECRET_PATHS`. Dedicated key
  `$CDAMUX_HOME/keys/opencode` → `ANTHROPIC_API_KEY` (provider: Anthropic, as the tier rows).
- **(d) not disarmable**: config, plugin and guard are unwritable; project config off and
  its files read-only; the plugin dirs of `OPENCODE_CONFIG_DIR` read-only.
- **(e) web**: proxy domains `api.anthropic.com` only without `--web`; plugin + policies.
- **Tests** (no binary): `opencode_worker_escapes_fail_under_the_cdamux_sandbox` replays
  every Grok / Codex escape under the real supervisor and `sandbox-exec`, plus OpenCode's own
  files, then runs the rendered plugin under node (guard verdicts, hook rejection, status
  mapping); `opencode_rendering_denies_by_default_and_web`.
- **UNVERIFIED** (needs a live OpenCode): the `opencode --version` format (gate: first
  `X.Y.Z` word ≥ 2.4.6); v2 paths (logs, cache, `service.json`: if one lands outside
  `home/`, the write is denied and OpenCode fails closed); last-match order of
  `permissions` and `*` as an action; `policies` in a config file; the plugin shape
  (`{ id, setup(ctx) }`), a throw in `execute.before` rejecting the call, event and field
  names; the standalone child server needing a loopback TCP bind (the profile allows none:
  closed); the managed config paths under `/Library` being unreadable; the TUI having no
  `-m` (the `opencode` tier rows pass `-m … --variant`).
- **Flip to guarded** when `opencode_live_check_under_the_cdamux_sandbox` (ignored test)
  passes on the owner's host: add `opencode` to `GUARDED_CLIENTS` (macOS), drop it from the
  refused list in `boundary_refusal_is_fail_closed`, update this amendment.

## Amendment 2026-12-08 (e) — Antigravity CLI on the cdamux OS sandbox: rendered, still refused

Owner 2026-12-08 (GO NEXT after #510): Antigravity (`agy`) on the same wrapper, same rule:
refused until (a)–(f) are verified live. The worker cannot run `agy`, so the rendering ships
with tests that need no binary and **Antigravity stays refused** (not in `GUARDED_CLIENTS`).
Sources read 2026-12-08: antigravity.google/docs/{settings.md,hooks.md,permissions.md,
sandbox,enterprise,changelog,cli/install,cli/reference}.

- **No per-run config**: agy reads `~/.gemini/antigravity-cli/settings.json` and
  `~/.gemini/config/hooks.json` only (no `--settings`, no relocation variable), so the
  worker runs with `HOME` = its sandbox `home/`; `CARGO_HOME` / `RUSTUP_HOME` keep the real
  toolchain dirs. Launch: `<cdamux> worker sandbox-run <host> -- agy [-i …]`.
- **Files** (`with_antigravity_boundary`, `worker_sandbox.rs` `agy_*`,
  `cdamux/config/worker-agy-hook.mjs`): `settings.json` (`modelProvider: gemini`,
  `toolPermission: strict`, `enableTerminalSandbox: false`), the named `cdamux` hook in
  `hooks.json`, read-only with `~/.gemini/config` (MCP, plugins) and `~/.agents`; the
  worktree's `.agents/` (hooks, MCP, plugins: no switch turns project config off), `.gemini`
  and other agents' dirs read-only; `~/.gemini` of the user unreadable.
- **(a) allowlist**: `PreToolUse` (matcher `.*`) → `worker-agy-hook.mjs`: `run_command`
  through `worker-codex-guard.mjs`, file tools allowed, web tools only with `--web`, any
  other tool (MCP, `send_command_input`, browser, unknown) denied; stdout
  `{"decision":"deny"}`. Second layer, since hook-failure behaviour is undocumented (assumed
  fail-open): the Claude `Bash(…)` rules as `command(…)` allow / deny rules (word prefix, else
  an anchored `regex:`), `mcp(*)` denied, `strict` asks for anything unlisted.
- **(b)**, **(c)**, **(f)**: as `grok` / `opencode` (no network git, helpers through the
  broker; the amendment (c) Seatbelt profile; `.gemini` joins `SANDBOX_SECRET_PATHS`).
  Dedicated key `$CDAMUX_HOME/keys/antigravity` → `GEMINI_API_KEY`.
- **(d)**: settings, hooks, hook script and guard unwritable; project agent dirs read-only.
- **(e)**: proxy domains `generativelanguage.googleapis.com`, `cloudcode-pa.googleapis.com`
  without `--web`; `read_url(*)` denied; the hook denies `search_web` / URL tools.
- **Tests** (no binary): `antigravity_worker_escapes_fail_under_the_cdamux_sandbox` (every
  shared escape under the real supervisor and `sandbox-exec`, agy's own files, `HOME`, then
  the rendered hook command on allowed / denied calls); `agy_rendering_maps_the_allowlist_and_denies_web`.
- **UNVERIFIED**: `agy --version` format (gate ≥ 1.5.16); `HTTPS_PROXY` honoured (else the
  API is unreachable: closed); the API-key host; hook failure / timeout behaviour; the
  `run_command` args field and the web fetch tool name; whether a repo `.agents/` or
  `trustedWorkspaces` widens permissions; the keyring left untouched with `GEMINI_API_KEY`;
  what agy writes under `HOME` (a write into the read-only `~/.gemini/config` fails closed);
  `strict` asking (a human prompt in the pane) rather than denying unlisted commands.
- **Flip to guarded** when `antigravity_live_check_under_the_cdamux_sandbox` (ignored test)
  passes on the owner's host: add `antigravity` to `GUARDED_CLIENTS` (macOS), drop it from
  the refused list in `boundary_refusal_is_fail_closed`, update this amendment.

## Amendment 2026-12-09 — Claude account config dirs (PRD-513, #514)

A Claude worker can run on another login: `CLAUDE_CONFIG_DIR=<dir>` of an account in
`[agents.claude.accounts]` (`--account`, else the caller's, else `default_account`).

- **Client unchanged, boundary first.** The client stays `claude`:
  `with_worker_permissions` renders and applies `--permission-mode dontAsk --settings
  <host>.json` as before; `env CLAUDE_CONFIG_DIR=<dir>` is prefixed to the final command
  afterwards (`account.rs` `with_account`). `worker_tmux` asserts the flags are the same
  with and without an account.
- **Merge of the account's `settings.json` (PRD-513 open question).** The dir is the user
  scope of that worker. Per the point 4 mechanism, allow and deny rules of managed,
  `--settings`, local, project and user scopes are concatenated and deny wins: an account
  cannot lift a template deny, but its allow rules are added to the allowlist, exactly as
  the primary config dir's are today. The user scope cannot be dropped for a worker
  (`--setting-sources` without `user` would also drop the cdamux status hooks wired in
  that dir). Decision: **refuse** an account whose `settings.json` has an allow rule
  covering a whole tool (`Bash`, `Bash(*)`, `Bash(:*)`, `Edit`, `Write`, `MultiEdit`,
  `NotebookEdit`, `PowerShell`, bare or with `*` / `:*` / `**`) or does not parse; narrower
  user allows stay the accepted residual of the Constraint below ("keep user-level allows
  narrow"). The check runs at spawn and at restore, before anything is created. Not
  verified live: the rule syntax variants a user could write for the same effect
  (`Bash(git:*)` is narrow by this test and was already the documented residual). Also
  not checked, same residual as the primary dir: a bare `WebSearch` / `WebFetch` allow
  (web without `--web`), `permissions.additionalDirectories`, and user hooks.
- **Restore.** The label is recorded as `account` on the agent doc and re-resolved at
  restore; a label no longer configured is refused (the conversation lives in that dir),
  and only the recorded account counts: a `default_account` added later never moves an
  old session. Old docs without `account` restore as before.
- **Not here.** Codex accounts (#517, `with_codex_boundary` links the chosen `auth.json`),
  `cdamux account add|list` (#515), Fleet (#516). cdamux never reads credentials.

## Amendment 2026-12-10 — writer flow, project opt-in, `--unguarded` for Claude

A default Claude worker could not finish the flow its preamble asks for
([[../prd/PRD-worker-writer-flow-unattended|PRD]], maintainer decisions 2026-12-10).

- **Explicit destination kept** (maintainer decision 2026-12-10, replaces the PRD's 1a
  wording). 2026-11-24 stands: only `git push [-u] [--force-with-lease…] origin
  HEAD:refs/heads/<own>` is accepted. The colon-less `origin <own>` and bare pushes stay
  refused, since local git state picks where they land; the refusal prints the accepted
  form.
- **`push.autoSetupRemote`** (any git boolean, or valueless) is modeled, so it no longer blocks the
  explicit form: it only changes a push that names no refspec, and those stay refused.
- **gh credential helper** (maintainer decision 2026-12-10). A URL-scoped
  `credential.<url>.helper` passes when its value is empty (the reset line) or exactly
  `!<absolute path ending in /gh or /.gh-wrapped> auth git-credential`, as written by
  `gh auth setup-git`; the path holds no shell metacharacter. Any other value stays
  refused. The guard checks the file name, not what that binary is.
- **New allow rules**: `git switch -c`, `git checkout -b`, `git apply`,
  `gh pr edit --body-file`, `gh issue list`. Only the spawn branch can be pushed. `git
  apply` writes any file the patch names under the cwd, even outside a repository, so the
  guard runs it only as a plain line inside the worktree's own repo, and both layers refuse
  `--unsafe-paths` and its abbreviations. Not added: `git ls-remote` (`--upload-pack` runs a
  command).
- **Spawn branch pinned.** `git switch -c` / `checkout -b` let a worker move `HEAD`, which
  the renderers read, so `cdamux worker spawn` records its branch on the agent doc
  (`branch`; the worker can only read that doc). `restore` of a worker whose client gets
  own-branch rules (Claude, Codex, Grok, Cursor) is refused when the record has no
  `branch` (workers spawned before this) or when `HEAD` is on another one.
- **Project opt-in.** `[worker.projects."<main checkout>"] allow = [...]` in the user
  config (never a repo file: the worker could edit it). Each prefix renders `Bash(p)` and
  `Bash(p *)` and reaches the guard as `--allow=<p>`, where one plain line starting with it
  skips the runner and tool-form refusals; push, `gh` and deny rules still apply. A spawn
  is refused when an entry is empty, holds a metacharacter or `*`, or is a bare shell,
  interpreter, runner, wrapper, `git` or `gh`. Claude workers of `cdamux worker spawn`
  only.
- **`--unguarded` on Claude** (amends 2026-12-07 (b), where guarded clients ignored it):
  the settings have no `PreToolUse` guard and the worker runs `--permission-mode default`
  (amends point 2 for this flag only; `dontAsk` stays the default). Allow and deny rules
  stay. Per spawn only: `[agents.claude] unguarded = true` stays ignored. Recorded on the
  agent doc, kept by restore, warned at spawn; the orchestrator never adds it on its own.

Residual risks: an opted-in tool that runs commands (`dotenvx run -- …`) runs anything,
unchecked except for text naming a push or `gh`. Without the guard, the text deny rules are
the only push limit (another branch is reachable). In `default` mode, "Yes, don't ask
again" writes a settings file shared by the repo's workers, so one approval widens later
ones. `git switch -c` / `checkout -b` let a worker leave its spawn branch; a commit made
there is published only through `HEAD:refs/heads/<own>`, `<own>` staying the spawn branch
across restores.

## Amendment 2026-12-10 (b) — guards are the `cda-hook` binary (PRD-533, #534)

The JS guards (`worker-push-guard.mjs`, `worker-codex-guard.mjs`, `worker-agy-hook.mjs`
and the kit copy) are replaced by one Rust binary, `cda-hook` (`cdamux/crates/cda-hook`,
std + `serde_json`). Same allow/deny table, same stdin JSON, exit codes and stderr text,
with one deliberate change: an unreadable payload now blocks (exit 2; the JS push guard
exited 0). `CDA_HOOK`, when set, is that path or nothing (no fallback). The recorded JS
cases are a table test (`tests/fixtures/guard_cases.jsonl`) and the shell suites
(`test_agents.sh`, `cdamux/hooks/test.sh`) now run the binary. The writer-flow guard rules
of the amendment above (`push.autoSetupRemote`, gh credential helper, `git apply`,
`--allow=<prefix>`) are ported, with their own tests in `tests/guards.rs`.

- **Hook commands.** Claude: `'<abs cda-hook>' push-guard '<own>' '<default>' '<worktree>'
  '<kit>' || exit 2` (placeholder `__CDA_HOOK__`; the two templates stay identical).
  Codex / Grok / OpenCode: `cda-hook codex-guard …`. Antigravity: `cda-hook agy-hook <web>
  <codex-guard argv>`. Cursor `guard.json` holds one `argv`. Wherever this ADR says
  `node worker-*-guard.mjs`, read the matching `cda-hook` subcommand.
- **Fail closed.** The path is absolute or nothing: cdamux takes `CDA_HOOK`, else the
  binary next to the running `cdamux` (the Nix package ships both), else `PATH`; orch.sh
  `CDA_HOOK`, else `PATH`. Not found → no guarded worker (spawn refused / `orch: cda-hook
  not found …`). A binary the sandbox could write is refused like `cdamux` itself.
- **No node, no copies.** orch.sh no longer needs node nor copies a guard into
  `.orch/run/` (ADR-020 point 1 has nothing left to replace); cdamux no longer writes
  `.mjs` files under `$CDAMUX_HOME`. Old copies left by earlier runs are ignored.
- **Not here.** cdamux session hooks (#535) and kiss hooks (#536) still run on node; the
  sandbox broker keeps its `node` for the status hooks until #535.

## Amendment 2026-12-11 — rebase only to catch up

Maintainer rule: **always rebase, never merge**, when a PR branch catches up with the
default branch. It replaces "or merges the updated base" in point 3. On fluffmind PR #250 a
pr-fix commit (`2d94219`, "merge main into feat/244-issue-244") made GitHub refuse the
rebase merge ("This branch can't be rebased"), and `merge-lock.sh` only merges with
`--rebase`.

- `git fetch origin <default>`, `git rebase origin/<default>`, re-run the repo verify,
  then `git push --force-with-lease=refs/heads/<own>:<remote head before the rebase>
  origin HEAD:refs/heads/<own>` (Codex / Grok: `cdamux worker push --force-with-lease`).
- Written in the worker preamble, `cda-dev/prompts/worker.md` and `pr-fix.md`, and
  `cda-orchestrator`.
- Prompt rule only: the `git merge [--no-edit] origin/<default>` allow rules and the push
  guard are unchanged.

## Amendment 2026-12-11 (b) — writer-flow parity: gh, foam-board, rm, body file, reads

Workers still stopped short of the flow their prompts ask for
([[../prd/PRD-worker-flow-round-2|PRD]] 1a, 2a, 3a,
[[../plans/PLAN-worker-flow-parity-permissions|plan]]). Both templates stay identical.

- **gh (1a).** New allow rules `gh issue comment *`, `gh run view *`, `gh auth status`
  (the guard already judged them). Never `gh *` or `gh api *`. **`gh issue create`** now
  needs a planner: `cdamux worker spawn --planner` (Claude only; recorded on the agent doc
  as `planner`, kept by restore) adds `Bash(gh issue create *)` and passes
  `--issue-create` to the guard; without it the guard refuses the command. orch.sh workers
  are never planners.
- **`foam-board.sh`.** Allowed by `<kit>/skills/core/cda-kanban/scripts/foam-board.sh`,
  by `<claude config dir>/skills/cda-kanban/…` (placeholder `__SKILLS__`) and by
  `~/.claude/skills/cda-kanban/…`, with or without a leading `bash`. The guard runs it only
  when the path resolves (links, `~/`) to the kit's script, from the worktree's own repo,
  as one plain line with exactly `list-ready [--json]`, `path <id>`, `reconcile`,
  `claim <id>` or `set-status <id> <status>`; `<id>` is `[A-Za-z0-9][A-Za-z0-9._-]*`
  (no slash: the script takes a file path as an id). `--root`, `--repo`, `--write`, `--pr`
  stay refused. Rules naming an unknown kit or skills dir are not rendered. orch.sh finds
  the kit from the physical template path (an installed skill is a link into the kit).
  Prompts print the full path. The older bare-name rules (`foam-board.sh …`) stay: the
  guard holds them to the same forms and repo, but runs whatever `PATH` finds under that
  name, without resolving it to the kit.
- **`rm` (3a).** Allow rule `Bash(rm *)`, never alone: the guard refuses every `rm` line
  except `rm [-f] <file>…` as one plain line from the own repo, each target a file or link
  (not followed) whose directory resolves inside the worktree, not under `.git`, and
  unknown to git. No `-r`, `-d`, glob. An `--unguarded` Claude worker has no guard, so its
  settings drop `Bash(rm *)`.
- **Guard older than the template.** `cda-hook` comes from `$CDA_HOOK`, `PATH` or next to
  cdamux, so it can lag behind the template (kit updated, binary not rebuilt) and let any
  `rm` through. Before writing worker settings, both renderers ask it to judge `rm -rf x`;
  unless it exits 2, `Bash(rm *)` and the by-path `foam-board.sh` rules are dropped, with a
  warning on stderr.
- **`--body-file` / `-F` (3a).** Besides a worktree file, a regular file with one hard
  link whose resolved path is under `/tmp` or `$CDAMUX_HOME`, except `keys/`, `settings/`,
  `codex/`, `sandbox/`. `$CDAMUX_HOME` reaches the guard as a rendered argument
  (`--cdamux-home=<dir>`, placeholder `__CDAMUX_HOME__`, dropped when unknown), never from
  the environment. `--attach` and `--recover` are unchanged.
- **Read fallback (2a), an exception to point 1.** A denied command that only reads
  (`cat`, `grep`, `ls`, `head`, `tail`, `wc`, `find`, `sed -n`, `git log|show|diff|status`)
  is not a blocker: the worker reads with the Read, Grep or Glob tool, or one plain command
  per call, and lists the denial in its result. Any other denial (write, network, push,
  `gh`) stays an escalation. Written in `worker.md`, `pr-fix.md`, `reviewer.md`,
  `verifier.md` and the cdamux preamble.
- **Kept refusals.** The 2026-12-10 rules are not weakened: spawn branch pinned, no
  `checkout -B`, no `cherry-pick`, push only to `HEAD:refs/heads/<own>`, gh writes only
  from a literal line on the own repo with known flags.

Residual risks: a `/tmp` file holding someone else's secret can end in a PR body (resolved
path and one hard link only limit links into other places). `rm` of an untracked file
deletes work that git cannot restore. A planner can open issues on its own repo.

## Amendment 2026-12-12 — rtk-wrapped commands

> **Status: accepted (maintainer, 2026-12-12).** The guard code is card
> [[../board/rtk-guard-adr|rtk-guard-adr]] ([[../prd/PRD-rtk|PRD rtk]]); until it ships,
> an `rtk` line stays denied. The maintainer's PR #592 decisions are folded in. rtk facts
> come from its README and from `docs/usage/{AUDIT_GUIDE,FEATURES,TRACKING}.md` and
> `docs/TELEMETRY.md` (read 2026-12-12). Those docs were not checked against a binary;
> what they do not cover is listed under "To verify on v1.3.0" below.

Maintainer decision Q4b (2026-12-12): rtk (a CLI proxy that runs a command and compresses
its output, with agent hooks that rewrite commands into their `rtk` form, e.g. `rtk init -g`
for Claude Code: `git status` → `rtk git status`) is used everywhere, workers included, and
this amendment comes before any trial. Today a line starting with `rtk` matches no allow
rule and is denied; nothing is open.

- **Pinned release**: **v1.3.0** (2026-11-30), the latest stable. `dev-1.4.0-rc.*` are
  pre-releases and are not used. Linux release assets: `rtk-<target>.tar.gz` (full) and
  `rtk-oss-<target>.tar.gz`.
- **Telemetry stays disabled** (decided). Upstream it is off by default and opt-in only
  (`rtk init` consent or `rtk telemetry enable`); once enabled it sends a daily HTTPS POST
  to RTK AI Labs. The kit never runs `rtk init`, every rendered config sets
  `[telemetry] enabled = false`, the rewritten command and worker environments set
  `RTK_TELEMETRY_DISABLED=1` (blocks it whatever the consent), and the guard refuses
  `rtk telemetry`. Tested. A source build without `RTK_TELEMETRY_URL` compiles the
  telemetry out, so the package does not set it.
- **Edition and pipeline allowlist** (decided, "rtk a", maintainer 2026-12-12; replaces
  the "OSS edition only" proposal): the kit packages the **full edition** (`rtk-<target>`,
  Apache-2.0 + BUSL-1.1; BUSL grants free production use, only resale as a service is
  excluded). A pipeline "can rewrite commands and send content to the models it
  declares", so pipelines are an allowlist by name, per role:
  - community / shared pipelines (`rtk pipeline add github:…`): forbidden everywhere;
  - built-in "make the agent write less": on everywhere; delivered as the kit rule
    [`rules/02-adhd-output.md`](../../rules/02-adhd-output.md), not by rtk (decided
    2026-12-13: rtk's directive needs `rtk init`);
  - built-in "compress everything the agent reads": interactive sessions and
    orchestrators only; **off for every worker** (a compressed read can hide the exact
    line a code-editing worker must change; every worker can edit code);
  - built-in "big file reads to a cheaper model" and `rtk-proxy`: off everywhere for now
    (content to another provider, API key); revisit after the fluffmind baseline.
  - `[display] pro_hint = false` in every rendered config.
- **How the allowlist is enforced**:
  1. The kit renders every rtk config, never rtk: the Nix module writes the interactive /
     orchestrator one; cdamux and orch.sh write one per worker under
     `$CDAMUX_HOME/rtk/<session>/` (0600) and point rtk at it (env or flag from the pinned
     release). Each names the allowed built-in pipelines and nothing else.
  2. The guard refuses every pipeline-management command (`rtk pipeline add|install|
     enable|…`, any form that changes the pipeline set) and `rtk-proxy`.
  3. Rewrite gate: `cda-hook` rewrites to rtk only when the active rtk config is
     byte-identical to the rendered one and rtk lists no pipeline outside the role's
     allowlist; otherwise the typed command runs unchanged, with one warning line. A
     worker that edits its rtk config loses rtk; it never gains a pipeline.
  4. Sandboxed workers (Codex, Grok): the rtk config dir is read-only in the profile.
- **One authority, `cda-hook` rewrites** (decided, PR #592). Worker settings carry no rtk
  hook, and interactive Claude sessions use the same path (no `rtk init`). `cda-hook` stays
  the only `PreToolUse` hook that rewrites: it judges the command as typed and, only when it
  allows it and rtk has a form for it, answers with the rewritten `rtk …` command
  (`updatedInput`). The guard never judges one text while another runs. Reason: matching
  hooks run in parallel and whether other hooks or the permission rules see the original
  or the rewritten input is not established.
- **An `rtk` line typed by the worker** is judged by the argv it runs, from a closed table
  in `cda-hook` (`push_guard.rs`, shared with `codex_guard.rs`). The table must be closed:
  rtk runs any subcommand it does not know as a raw command.

  | rtk form | Judged as / verdict |
  | -------- | ------------------- |
  | `git`, `gh`, `cargo`, `go`, `pytest`, `mypy`, `ruff`, `jest`, `vitest`, `playwright`, `tsc`, `prettier`, `next`, `golangci-lint`, `pnpm`, `npm`, `npx`, `pip`, `prisma`, `docker`, `kubectl`, `aws`, `psql`, `gt`, `curl`, `wget`, `ls`, `tree`, `wc`, `grep`, `rg`, `find`, `ast-grep`, `diff` | `<tool> <args>` |
  | `bypass <cmd …>`, `proxy <cmd …>`, `test <cmd …>`, `err <cmd …>`, `summary <cmd …>` (run any command) | `<cmd …>` |
  | `read <file>`, `smart <file>`, `json <file>`, `log <file>`, `deps [path]` (file readers) | `cat <file>` |
  | `gain`, `discover`, `session` (local reports) | allowed; `gain --reset` / `--yes` refused (deletes the tracking data) |
  | `--shell` (on `test`, `err`, `summary`), `run` | refused (a whole shell script as one argument) |
  | `init`, `config`, `telemetry`, `pipeline`, `rtk-proxy`, `hook`, `learn` (`--write-rules` writes agent rules), `smart --force-download` / `--model` | refused |
  | `env`, `lint`, `format`, `recall`, `rewrite`, `verify`, `hook-audit`, `cc-economics`, any other subcommand or flag | refused (not in the table) |

  Global flags: only `-v` / `-vv` / `-vvv` / `--verbose` and `--skip-env`. Per-subcommand
  flags that differ from the tool's own (`rtk grep --max-len|--max|--context-only`,
  `rtk read --level|--max-lines|--head-lines|--tail-lines|--line-numbers`) are listed in
  the table one by one. Where rtk's syntax is not the tool's (`rtk find "*.rs" .`,
  `rtk kubectl pods`, `rtk pnpm typecheck`), the form is refused unless the table maps it
  exactly.
  The mapped argv then meets every existing rule: push whitelist, `gh` allowlist, literal
  fast path, wrapper and runner refusals, `--allow=` prefixes. One `rtk` prefix at most;
  `rtk rtk …` and an `rtk` word anywhere but the first word of a simple command are
  refused.
- **`rtk rewrite "<line>"`** is rtk's rewrite-only query, the one `cda-hook` can use:
  exit `0` or `3` prints the rewritten command (the code reflects Claude Code permission
  rules, never the guard's verdict), `1` means no rewrite, `2` a deny or a pipeline rule.
  `cda-hook` uses stdout on `0` / `3` only; otherwise the typed command runs unchanged.
  `[hooks] wrap_fish_scripts` stays `false` (its default).
- **Pushes stay plain git** (decided, PR #592): any `rtk` line that mentions a push
  (`rtk git push …`, `rtk bypass git push …`) is always refused, and the guard never
  rewrites a push line. The 2026-11-24 whitelist form is unchanged.
- **Template rule** `Bash(rtk *)` (both templates identical, point 3), rendered only when
  the installed guard refuses `rtk git push origin main` (the "guard older than the
  template" probe of amendment 2026-12-11 (b)); else dropped with a warning.
- **rtk's own writes** (decided, PR #592) go under `$CDAMUX_HOME/rtk/`. There are two
  stores:
  - tracking (every command line, its project path and sizes; SQLite, 90 days): default
    `~/.local/share/rtk/history.db` (`FEATURES.md` says `tracking.db`; the docs disagree).
    Redirected with `RTK_DB_PATH` (highest priority) or `[tracking] database_path`;
    `[tracking] enabled` and `history_days` also exist;
  - recall (raw output of failed or truncated commands; upstream default: gzip in SQLite,
    `~/.local/share/rtk/recall.db`, 30 days): **disabled** (maintainer, 2026-12-12). Every
    rendered config sets `[retriever] mode = "disabled"`, so no raw output is stored and
    `rtk recall` stays refused. Full output comes from the plain command.

  Sandboxed clients (Codex, Grok): the rtk binary lies outside every sandbox-writable dir
  (like `cdamux`, `exe_outside`), and the profile grants that dir only what rtk needs.
- **Right binary**: another crate named `rtk` exists on crates.io; the package builds from
  the rtk-ai release tag, and `rtk gain` must work.
- **Tests**: every `guard_cases.jsonl` case that has an rtk form gives the same verdict
  with the prefix; each refused rtk form above has its own case; the rendered settings hold
  one `PreToolUse` hook; rendered rtk configs per role hold exactly their allowlist and
  `pro_hint = false`; each pipeline-management form is refused; the rewrite gate is off
  when the config differs or an extra pipeline is listed.

**Verified on v1.3.0** (2026-12-13; report by the orchestrator: the installed Nix build of
PR #606 run with a temp `HOME`, plus the v1.3.0 docs and `engine/builtin/terse.toml` for
pipeline files and directives). If a fact contradicts this amendment, it comes back to the
maintainer:

- [x] **Pipelines**: built-ins are `rtk:default` (rewrite + lossless proxy normalize),
  `rtk:posthook` (lossy PostToolUse compression) and `rtk:terse`; "write less" is the
  `terse-output` directive (`[[directive]] use = "terse-output"`). There is no `pipeline
  list`: `rtk pipeline show` prints the resolved pipeline, `rtk pipeline status` the active
  one. User files: `~/.config/rtk/pipeline.toml`, `pipelines/*.toml`. Community pipelines
  come through `pipeline search` / `add` / `promote`.
- [x] **Config redirect: none** (no `RTK_CONFIG` / `RTK_HOME`). Config and pipeline dirs
  follow `XDG_CONFIG_HOME`, which the wrapped `git` / `gh` would inherit, so a rewritten
  line never sets it. Per-path env vars exist: `RTK_DB_PATH`, `RTK_RECALL=0`,
  `RTK_TELEMETRY_DISABLED=1`, `RTK_NO_TOML=1`.
- [x] **Full edition**: the source build with default features has the pipeline engine.
- [x] **Project files** (`.rtk/pipeline.toml`, `.rtk/pipelines/*.toml`, filters): skipped
  until `rtk trust` in that directory (or `RTK_TRUST_PROJECT_FILTERS`), tied to a SHA-256
  of the content. `rtk trust` is refused to workers.

**Directives** (maintainer, 2026-12-13): rtk directives stay unused and the kit never runs
`rtk init`; "write less" is a kit rule in `rules/*.md` instead.

**Accepted (maintainer, 2026-12-13) — the worker allowlist covers the wrapped argv**
(replaces the "Template rule" bullet above). The push guard only refuses specific commands; Claude's allow rules are what limit a worker. A `Bash(rtk *)` rule would
open every tool of the table (`rtk curl`, `rtk docker`, `rtk git reset`), and a rewrite
answered with `permissionDecision: "allow"` would auto-approve whatever the guard does not
refuse. So: no `Bash(rtk *)` rule; the Claude guard reads the rendered settings (as
`codex-guard` does) and allows or rewrites an rtk form only when the inner argv matches a
worker allow rule and no deny rule (deny wins).

**As built (first guard PR), where it differs from the text above** — no per-worker config
exists, so:

- an rtk command runs only as one plain literal line starting with `rtk`;
- every rtk command gets `RTK_TELEMETRY_DISABLED=1 RTK_RECALL=0 RTK_NO_TOML=1
  RTK_DB_PATH=$CDAMUX_HOME/rtk/history.db` in place of a rendered config;
- the gate is "no user pipeline file and `RTK_TRUST_PROJECT_FILTERS` unset" (not a
  byte-identical config); pipeline files are looked for under the XDG config dir and under
  `~/Library/Application Support` (macOS; where rtk 1.3.0 reads there is not verified);
- a rewrite is asked only for a line the closed table maps to itself, and taken only when it
  is exactly `rtk <typed line>`, so nothing runs that was not judged; reads (`cat`, `head`,
  `tail`, `git show`) are never rewritten; `rtk rewrite` gets 2 s;
- `rtk grep` / `rtk rg` refuse `--pre`, `--pre-glob` and `--hostname-bin`;
- `$CDAMUX_HOME/rtk/` is private: `--body-file` may not name it;
- Claude workers only. Codex keeps refusing `rtk`; interactive sessions are not rewired;
  `pro_hint = false` is rendered in `~/.config/rtk/config.toml` by the Nix module
  (`cda.aitools.rtk` with `deploy.enable`, card `rtk-config-nix`); without it, it is left to
  the owner of that file. The module renders no pipeline file.

**No read rewrite for workers** (maintainer, 2026-12-12): `cda-hook` never rewrites
`cat`, `head`, `tail` or `git show` on a worker, whatever `rtk rewrite` answers. `rtk read`
drops comments by default and `rtk git show` windows large blobs: the same risk as
"compress reads". Tested.

Residual risks (accepted with the amendment): `rtk discover` reads Claude Code history,
with `--all` across projects; rtk is one more program between the verdict and
the run; a rewrite bug in rtk could run something other than the judged command (pinned
version, equivalence tests). `rtk bypass` and the wrappers reopen any command, so their
inner argv must always be judged. The local tracking records every command line under
`$CDAMUX_HOME/rtk/` (workers' commands may hold paths or names; same trust as the events
journal). A Claude worker's Bash can still write its rtk config (Bash writes anywhere,
point 3 constraint); the rewrite gate turns that into "no rtk", not a new pipeline, but a
worker running `rtk` itself with a config it wrote is only stopped by the guard's table.
rtk's compressed output can hide a line an agent needed; that is a quality risk, not a
boundary one (hence "compress reads" off for workers).

## Amendment 2026-12-14 — `--web` for Grok and Cursor

Maintainer order 2026-12-14: `cdamux worker spawn --web` works for the Grok and Cursor
clients, the same way it already does for Claude and Codex. Sources read 2026-12-14:
docs.grok.com/build/{cli/reference,features/permissions,settings/reference} (pages last
updated 2026-12-01 / 2026-12-08); grok-build user guide
`26-config-reference.md`, `22-permissions-and-safety.md` (main); `xai-grok-permission-rules`
`rules.rs` (`WebFetch` / `WebSearch` filters); `xai-grok-shell` `config.rs`
(`disable_web_search` is the config value OR the CLI flag). Live on this host: `grok`,
`cursor-agent` and `agent` are grok-cli 2.0.15; `cursor-agent --help` says
`--disable-web-search` disables web search and web fetch. `web_search` is a read-only
tool that does not prompt, including under `dontAsk`, unless a deny rule or a hook
blocks it. `web_fetch` is off unless `GROK_WEB_FETCH=1` or `[features] web_fetch`
(requirements pin: holds against env and the command line). Project `.grok/config.toml`
cannot set `disable_web_search` or `features.web_fetch` (only mcp, plugins, permission).

- **Grok (macOS)** was already mapped (amendment 2026-12-08 (c)): no
  `--disable-web-search`, `disable_web_search = false`, `WebFetch(*)` in the worker
  `GROK_HOME` allow list, `GROK_WEB_FETCH=1`, proxy any host name. Without `--web` the
  flag, the config key, `GROK_WEB_FETCH=0` and the Grok-domain proxy all stay. Help text
  that said "refused for other clients" was stale for this client. Linux is unchanged:
  no renderer, `grok` workers stay refused, `--web` included.
- **Cursor** (`cursor`, `cursor-agent`, `agent`) stays outside the boundary. Spawn still
  needs `--unguarded` or `[agents.cursor] unguarded = true`. The opt-in launch is now
  per process, not the user's `~/.grok/config.toml` or `~/.cursor/cli-config.json`:
  - without `--web`: `GROK_WEB_FETCH=0 <command> --trust --disable-web-search`. The
    best-effort hook still denies a tool whose name contains `web` when the agent
    record has no `web: true`.
  - with `--web`: `GROK_WEB_FETCH=1 <command> --trust --allow 'WebFetch(*)' --allow WebSearch`.
    The agent record stores `web: true` (restore re-renders the same line; the spawn
    lifecycle item is that record, as for Claude). The hook does not deny those tools.
    `--allow` is a per-invocation rule (docs). The push guard, MCP denial and secret-dir
    denial are unchanged. There is still no write confinement and no OS sandbox.
- **Not done, on purpose.** No edit of `~/.grok` or `~/.cursor/cli-config.json` (that
  would grant web to every session). No private `GROK_HOME` for Cursor (it would drop
  the user's login; Grok workers already have their own home and a dedicated key).
  opencode and antigravity stay refused.
- **Residual (unverified live).** A user `disable_web_search = true` keeps Cursor web
  search off even with `--web` (the flag only forces the disable; there is no
  force-enable). A requirements pin on `features.web_fetch` beats `GROK_WEB_FETCH`.
  A pre-unification `cursor-agent` that rejects `--disable-web-search` or `--allow`
  fails at launch. Not run: a live Cursor worker fetching a page. Grok's own
  "not run with a real grok" residual (amendment 2026-12-08 (c)) stands; the flag
  text was checked on 2.0.15.

## Amendment 2026-12-14 — `migrate-layout.sh` on the worker's own worktree

Issue #632: a guarded worker was denied
`bash ~/.claude/skills/cda-foam/scripts/migrate-layout.sh <worktree> --dry-run`, so every
ADR-025 migration had to be respawned unguarded. The script is now a kit form.

- `bash` or `sh` of the kit's `skills/core/cda-foam/scripts/migrate-layout.sh`: the kit
  path, the `install.sh` skill link (`~/…/cda-foam/scripts/migrate-layout.sh` or that
  absolute path), or a relative path that canonicalizes to that file.
- Arguments are exactly `<worktree>` or `<worktree> --dry-run`. `<worktree>` is `.`
  only when the cwd is the worktree root, or any path that resolves to that root.
- A `..` segment in the script path is refused before canonicalization. Another
  directory, an extra flag, or `--dry-run` before the path is refused.
- doc-hygiene and foam-board forms are unchanged. A different script the worker writes
  stays a worktree script, not this form.

## Amendment 2026-12-16 — Fluffmind: mapped-folder guard (K3), CLI allowlist and sandbox (K5)

Owner 2026-12-16, card [[../board/kit-fluffmind-2|kit-fluffmind-2]], fluffmind brief
`agents-kit-brief` K3 / K5, fluffmind ADR-034 (Fluffmind is the only git writer of a
repo's mapped folder) and PRD-052. Skill `cda-fluffmind` (slice 1) is the way in. Code:
`cda-hook/src/fluffmind.rs`, `worker_sandbox.rs` (`fluffmind_paths`, `add_fluffmind`,
`fluffmind_codex_entries`).

- **K3, mapped folder (a convenience, not the boundary).** In a repo whose root (nearest
  ancestor with `.git`) holds `.fluffmind.toml`, the guards refuse Edit / Write /
  MultiEdit / NotebookEdit / apply_patch and the shell writes `>`, `>>`, `>|`, `&>`,
  `tee`, `mv` (source or destination), `rm`, `cp` (destination, `-t`), `git
  add|rm|mv|restore`, `git checkout … -- <path>` and the files a `git apply` patch names
  (`---` / `+++` / rename / copy headers, from the repo top) (also after `-C <dir>`, and
  after a `cd <dir>` earlier on the line) whose target lies under the mapped `folder` —
  the repo root itself included when the folder is the vault root — as written or with
  links resolved. The mapping file `<root>/.fluffmind.toml` is protected the same way
  (rewriting `folder` would free the old one). The message names skill `cda-fluffmind`
  (`fluffmind note write|create|patch|move …`). Reads stay allowed.
  - Mapping read like fluffmind: a regular file (never a link) of at most 64 KiB;
    `folder` a one-line TOML string, trailing `/` dropped, absent = `""` = the vault root,
    i.e. the whole repo; a leading `/`, a backslash, an empty or dot segment (`..`) — the
    A6 `check_id` rule —, a duplicate key, a non-string value or a line without `=`
    above the first table: **no guard**, never a crash. No TOML parser (`cda-hook` stays
    std + `serde_json`, PRD-533): the multi-line arrays and `"""` / `'''` strings of other
    keys are skipped by bracket / quote counting.
  - Wiring, per client:
    - Claude: the push-guard hook, whose template matcher is now
      `Bash|Edit|Write|MultiEdit|NotebookEdit` (one hook, both templates identical; an
      older `cda-hook` passes non-Bash calls with exit 0, so a lagging binary never blocks
      edits).
    - Codex: `codex-guard` on Bash and apply_patch; `Edit` / `Write` payloads with a
      `file_path` are judged on that path (worktree + K3).
    - OpenCode: the plugin sends `edit` / `write` (`filePath`) to the guard as `Write` and
      `patch` / `apply_patch` (`patchText`) as `apply_patch`; a call with no path or patch
      is denied (arg names unverified live, like the rest of the plugin).
    - Antigravity: `agy-hook` checks the target of `write_to_file`,
      `replace_file_content`, `multi_replace_file_content`, `write_file`, `edit_file`
      in-process (`TargetFile`, `AbsolutePath`, `file_path`, `filePath`, `path`; names
      unverified, a call naming none is left to the sandbox).
    - Grok Build: only its shell tool (`run_terminal_command`) reaches the guard; its hooks
      match `Bash` only, so **Grok's file tools are not covered**.
  - Not the boundary: the shell parse is rough (no `$`, glob, heredoc or alias
    expansion; `git add .` / `-A` pass), other write programs (`sed -i`, `touch`,
    scripts) are not modeled, interactive (non-worker) sessions are not wired, and Cursor's
    hook is not a boundary (amendment 2026-12-07 (b)). People and other CLIs are unguarded.
    **The boundary is the repo's `mapped-folder` PR check** (fluffmind A9).
- **K5, CLI forms.** The guard (`push-guard` and, through it, `codex-guard`) holds every
  line naming `fluffmind` (bare or by path) to one plain literal line and, per argv:
  - allowed: `fluffmind note …`, `fluffmind outbox list|retry …`, `fluffmind agent status …`;
  - ask (refused with "ask them through `cdamux msg send --to <parent> --kind ask`"):
    `outbox apply`, `outbox drop`, `agent login` (`--desktop` included), any `--yes`;
  - refused: the bare `fluffmind` and any leading flag (the desktop app / server), `serve`,
    `mcp`, `--data-dir`, any other subcommand.
  - Template text rules: allow `Bash(fluffmind note *)`, `Bash(fluffmind outbox list[ *])`,
    `Bash(fluffmind outbox retry[ *])`, `Bash(fluffmind agent status[ *])`; deny
    `Bash(fluffmind -*)`, `serve*`, `mcp*`, `outbox apply*`, `outbox drop*`, `agent login*`,
    `*--data-dir*`, and the launchers / services `Bash(open *)`, `Bash(launchctl *)`,
    `Bash(systemctl *)`, `Bash(schtasks *)` (`brew *` was already denied). No exact
    `Bash(fluffmind)` rule: Antigravity maps it to a word prefix that would deny every
    `fluffmind` command; the guard refuses the bare form instead.
- **K5, sandbox** (`fluffmind_paths`, from fluffmind `cli.rs` `credentials_file`,
  `writer.rs` `state_dir`, `main.rs` `data_dir`): config / state dir = macOS
  `~/Library/Application Support`, else `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME` or
  `~/.config` / `~/.local/state`; data dir `$FLUFFMIND_DATA_DIR` or `~/.fluffmind`.
  - cdamux Seatbelt profile (Grok, OpenCode, Antigravity): `<config>/fluffmind/credentials.toml`
    readable and not writable, `<state>/fluffmind/outbox` readable and writable, the data dir
    (`fluffmind.db`, `keys/`) in `denied` (read and write, after every allow); `fluffmind`
    joins `BUILD_TOOLS` (its install root is readable); the loopback ports of the
    `http://127.0.0.1|localhost|[::1]:<port>` origins in `credentials.toml` (the local agent
    service, read at each `sandbox-run`) are reachable directly, with `NO_PROXY=localhost,
    127.0.0.1,::1` (the CONNECT proxy refuses loopback); no other local port.
  - Codex profile: the same three entries (`read`, `write`, `deny`).
  - Claude workers have no OS sandbox (the CLI runs as the user): template `Read` denies on
    `~/.fluffmind/**`, `~/Library/Application Support/fluffmind/**` and
    `~/.config/fluffmind/**`, so the Read tool cannot open the data dir, the deploy keys or
    the plain tokens of `credentials.toml`. Same limit as the `~/.ssh` denies: a Bash reader
    (`cat`) is not filtered by them.
  - **Gaps**: a remote (non-loopback) origin is not added to the proxy allowlist: it is
    reached only with `--web`. Codex's sandbox has no network without `--web` (no per-host
    rule), so a Codex worker's writes queue in the outbox (exit 4) and the skill relays
    that to the user. The service port is read when the sandbox starts: a port change needs
    a worker restart. Windows paths are not modeled (no Windows sandbox). Antigravity's
    `HOME` is a sandbox home, so the CLI looks for `credentials.toml` (and the outbox)
    under it, not under the user's: it may find no credential there (exit 2).
- **Tests**: `cda-hook/tests/fluffmind.rs` (each denied K3 form, reads, paths outside the
  folder, no / bad / linked mapping, the vault-root default and the root itself, the
  mapping file, `git apply|restore|checkout`, agy write tools, the Grok shell payload,
  Codex `Write` with a `file_path`; each K5 allow / ask / deny
  form through `push-guard` and `codex-guard` with the template, the launchers),
  `fluffmind.rs` unit tests (mapping parse, shell targets, CLI table), the OpenCode plugin
  node check in `worker.rs` (edit / write / patch through the guard, K3 included),
  `worker_sandbox.rs` (`fluffmind_files_under_the_worker_profile` under the real
  `sandbox-exec`: credentials read-only, outbox writable, data dir unreadable and
  unwritable, the service port open and another one closed; ports and Codex entries).

## Amendment 2026-12-16 (b) — the SSH agent reaches cdamux sessions

Sessions lost `SSH_AUTH_SOCK`: tmux's `update-environment` marks it removed
(`-SSH_AUTH_SOCK`) in a session created by a client that does not have it, so
`git fetch` / `git push` over SSH failed (the key is passphrase-protected and only the
agent holds it). Owner decision 2026-12-16 (option A): keep git over SSH.

- cdamux creates every session with `-e SSH_AUTH_SOCK=<socket>`: the spawner's, else the
  tmux server's global one; neither, then nothing is set. The Codex / Grok git record
  takes the same value.
- **Accepted risk:** a Claude worker gets the same SSH access as the workstation. The
  agent also holds the `motoko-agent-ops` key, so a worker, and any repo code it runs,
  can SSH to the Motoko server. Wanted: `motoko-ops` work needs it. The command
  allowlist and the guard do not restrain what allowed repo tooling runs.
- Sandboxed commands of the other clients are unchanged: no agent socket (point (f)).
- Rejected: a dedicated GitHub-only agent; HTTPS through the `gh` credential helper.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep bypass flags, rely on prompts | Prompt-only boundary; the audit's C3 |
| `--allowedTools` on the command line | Same rules but no deny list, long argv, two code paths |
| `.claude/settings.local.json` in each worktree | Read from the main checkout root in a worktree; untracked file can be committed |
| `--permission-mode auto` (classifier) | Not deterministic; headless denial must be predictable |
| `acceptEdits` (first version of this ADR) | Interactive dialogs invite click-through; "don't ask again" widens every worker of the repo |
| Text deny rules only for `git push` | `-uf`, `:ref`, quoted refs, `git -C`, `bash -c` slip past prefix matching |
| Deny `Edit(//**)` + allow the worktree | Deny wins over any allow; no carve-out possible |
| Refuse to start the tailnet API without an env token | Would silently disable the API on hosts whose service has no env wiring; minting keeps it on and still never open |

## Consequences

- **Positive**: the commands a worker types are held to the allowlist and the push
  guard, whatever the user settings allow; the orchestrator cannot launder an approval;
  the integrator never touches the maintainer checkout; remote input only reaches
  agents.
- **Negative**: commands outside the allowlist now stop headless workers (they report
  BLOCKED); codex/cursor workers lose capability until their CLI config allows it;
  the dashboard needs the token from `<config dir>/tailnet-token`.
- **Constraint**: this is not a sandbox. The repo's own tooling is allowed and can run
  anything: a worker can write `scripts/x.sh`, a test, a `build.rs` or an npm script that
  merges, force-pushes or installs globally, then run it through an allowed command;
  git aliases from the user's gitconfig are not resolved by the guard. The allowlist,
  denies and guard stop the commands an agent types, not the code it runs. Server-side
  branch protection (Q6) is the real guard for the default branch; keep user-level
  allows narrow (no `Bash(git:*)`).

## Amendment 2026-12-25 — one ref dir per worker (#1091)

Under bubblewrap a sandboxed worker could not commit: `<ref>.lock` does not exist at launch,
so nothing is bound for it, and a bound ref file cannot be renamed over. The worker needs its
ref's directory. Spawn now names the branch `worker/<run>+<name>/<name>` (`+` is in no run id
nor name), and Linux binds `refs/heads/worker/<run>+<name>/` and its reflog dir writable;
the helpers refuse links anywhere in both. A `.keep` file (ignored by git) stops a host
`git gc` from removing a mounted dir. Seatbelt keeps its literal paths.

Rejected: binding the run's shared dir with the sibling refs read-only. Packed sibling refs
have no file to bind, and a host rename over a sibling ref drops its mount.

Earlier `worker/<run>/<name>` worktrees are still accepted by the helpers and keep their file
binds: no widening, and no commit under bubblewrap.

## Amendment 2026-12-28 — return to the own branch (text guard)

Proposed with the PR; the maintainer decides at merge. A text-guard Claude worker
that made a throwaway branch could not get back. The template gains one exact
allow rule, `git switch <spawn branch>` (no wildcard, dropped when the branch is
unknown or is the default). It widens the allowlist by that line only: the push
form stays `HEAD:refs/heads/<own>`, and `git switch -c` could already move `HEAD`.
`git reset --hard`, `git checkout <branch>` and other switches stay refused.

## Amendment 2026-12-31 — the helpers accept two keys they already override

Factory slice 1.4. A repo that set `core.hooksPath` or `core.fsmonitor` could not publish,
although every git call of the helpers turns both off with `-c`, which wins over the repo
config and `config.worktree`. Both keys join the local config allowlist of amendment
2026-12-08, for `cdamux worker push|fetch|pr-create` whatever the client, and for
`cdamux run --mode pr-fix`, which shares the check and overrides both on its own git calls
too. The helpers' git still runs neither the hooks nor the monitor program.

The rule for this list: a key that names a program is accepted only when every helper call
overrides it. Filters, includes, `core.sshCommand`, URL rewrites, `hook.*` and every other
key stay refused. Rollback: remove the two keys.

## Amendment 2026-12-31 (b) — text guard: fewer false refusals of reads and messages

Factory slice 1.14, maintainer decision D3 (card option B): until the text guard is removed,
only false refusals of reads and messages are fixed. No new write form.

- **Pure readers first** (amends 2026-12-01, where push detection ran first): a literal line
  whose every command is `cat`, `grep`, `head`, `tail`, `wc`, `ls`, `jq`, `rg`,
  `shellcheck`, `cdamux msg|state get|worker ls`, `tmux ls`, `git
  log|show|diff|status|ls-files|ls-tree|rev-parse|merge-base` or a read form below is
  allowed before every text rule. A literal line runs exactly those argvs, so a reader
  cannot push. `git add|commit`, `gh`, `find` and `sed` keep the old order.
- **Quoted `=`**: on a literal line that is not all fast-path commands, the assignment,
  wrapper and `find -exec` rules judge the non-reader commands only.
- **Closed read forms** (`git_reads.rs`): `git grep`, `git branch`, `git ls-remote origin`
  (reverses "Not added" of 2026-12-10), `git worktree list`, `git for-each-ref` (no
  `--shell|--perl|--python|--tcl`, no signature atom: it runs `gpg.program`). Each has a
  prefix allow rule, so the guard refuses every other form (an opted-in prefix excepted).
- **Sibling worktrees** (amends K2): one literal `git -C <abs path>` command, closed flags,
  `status|diff` only with `--no-optional-locks`. The path is in the worker's own
  `git worktree list`, its `.git` leads back to the same common dir, no per-worktree config
  exists, and `status|diff` also need an index without submodules: the sibling's worker
  writes that tree, and git must not run a program it chose. On a literal line,
  `cd <path> && git …` is refused when `<path>` is outside the worktree; other lines with
  `cd` keep the text rules.
- **`gh api`**: `repos/<origin's repo>/compare/<base>...<head>`, no other word.
  `Bash(gh api *)` is never rendered.
- **Nix**: `flake metadata|show` with `--no-update-lock-file
  --no-allow-import-from-derivation`; a remote ref only when the user config lists it
  (`flake_refs`); `eval --apply` of `builtins.length` or `builtins.attrNames`.
- **`tmux ls`** bare only (a format runs `#(cmd)`).

Not done, on purpose (the sandbox replaces the text guard): `docker cp`, `gh pr edit <n>`,
`gh release download` rules, `orch.sh` opt-in, `git rebase --continue`, `git reset --soft`,
`env VAR=…`. The `grep` pattern with `{0,140}` denied by Claude Code itself (card case 2)
was not reproduced; no `Bash(grep *)` rule was added.

Residual: a worker can read the log, status and diff statistics of sibling worktrees, and
`tmux ls` shows the operator's session names.

## References

- Audit `orchestration-audit-fable.md` C3, H4, L4; owner decisions Q2, Q3, Q7, Q24, Q25
- Code: `skills/core/cda-dev/scripts/lib/agents.sh` (`orch_agent_settings`,
  `orch_render_settings`, `_orch_agent_exec`), `lib/graph.sh`
  (`orch_integrator_agent_run`), `cdamux-core/src/worker.rs`
  (`worker_settings_json`, `with_worker_permissions`), `restore.rs`,
  `cdamux/crates/cda-hook/` (`push_guard.rs`, `codex_guard.rs`, `agy_hook.rs`; the
  `.mjs` guards until 2026-12-10), `cdamux/config/worker-codex.rules`
  (`worker.rs` `with_codex_boundary`, `codex_git_entries`), `worker_git.rs` (helpers),
  `tailnet_api.rs` (`resolve_tailnet_token`, `send_gate`), `paths.rs`
  (`create_private_dir`)
- Tests: `tests/test_agents.sh`, `tests/test_integrator_worktree.sh`,
  `cdamux-core/tests/worker_tmux.rs`, `cdamux-core/tests/tailnet_send_gate_tmux.rs`
- Claude Code docs: permissions (rule syntax, scope merge, deny precedence), settings
  (precedence, worktree local file), headless (`-p` denial)
- Supersedes the bypass flags in [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] §6
