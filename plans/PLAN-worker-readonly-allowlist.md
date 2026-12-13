# PLAN — worker read-only allowlist

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-readonly-allowlist|PRD worker read-only allowlist]]
- **Card**: [[../foam/board/worker-readonly-allowlist|worker-readonly-allowlist]] (blocked by 534)
- **Date**: 2026-12-10

## Summary

Allow the read-only commands the audit found denied, plus `gh pr edit <n> --body-file`
and `gh api …/compare/…` on the own repo, and tell workers to pass `--head` to
`gh pr create`. Bound an opted-in `docker cp` to container → worktree, and make `orch.sh`
workers honour the per-project opt-in.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] §3 | Both `worker-settings.json` templates identical |
| ADR-019 amendment 2026-11-24 | No shell parsing; a false positive is a refusal, never a pass |
| ADR-019 amendment 2026-12-01 | The literal fast path judges exact argvs; this plan extends it |
| ADR-019 amendment 2026-12-07 | Builds on the "allowlist gap audit"; keep its cases green |
| ADR-019 amendment 2026-12-08 | Codex and sandboxed clients read the same template: new rules reach them |

## Coordination with #534

PR #542 is merged: the guard is the Rust `cda-hook`.

- guard: `cdamux/crates/cda-hook/src/push_guard.rs`
- guard tests: `cdamux/crates/cda-hook/tests/guards.rs`, `tests/fixtures/guard_cases.jsonl`,
  and `skills/core/cda-dev/scripts/tests/test_agents.sh`

Function names below are those of the former JS guard (`literalSafe`, `literalCommands`,
`reason`, `ghReason`, `applyReason`); in Rust: `literal_safe`, `literal_commands`,
`Guard::reason`, `Guard::gh_reason`, `Guard::apply_reason`.

PR #541 (card 530) also edits `cdamux/prompts/worker-preamble.md`: rebase on it.

## Scope

### In scope

Guard read forms (git, recursive grep, nix), template allow rules, numbered `gh pr edit`,
the per-project flake ref opt-in (cdamux config), both worker prompts, ADR-019 amendment,
`doc/configuration.md`, `cdamux/docs/client-parity.md`,
`cdamux/config/cdamux.example.toml`, the `docker` guard rule, and the per-project `allow`
opt-in for `orch.sh` worker and pr-fix workers.

### Out of scope

Every "keep refused" and "out of scope" row of the PRD, and every `gh api` form but the
compare read (Q4). Any `docker` rule in the templates. The opt-in for Codex and other
non-Claude clients, and for `orch.sh` reviewer, verifier and integrator. `flake_refs` in
`orch.sh`.

## Technical approach

- **Quoted globs need no new parsing.** `literalCommands` already takes `* ? [` inside
  quotes as literal. R1 and R2 are refused only because `grep` and `branch` are not fast
  path subcommands, so the line falls to the "git with globs" text rule.
- **Read forms**, closed flag lists (an unlisted or abbreviated flag is refused):

  | Command | Accepted |
  | ------- | -------- |
  | `git grep` | `-n -i -l -L -c -E -F -P -w -h -H -o -v -e <pat> -A/-B/-C <n> --cached --untracked --`, patterns, paths. Never `-O` / `--open-files-in-pager` (runs a program), `--textconv`, `--ext-grep`, `--no-index` |
  | `git branch` | `--show-current`; or `--list` (required) with `-r -a -v -vv` and patterns |
  | `git ls-remote` | `--heads --branches --tags --refs --exit-code --symref`, then the literal `origin`, then patterns |
  | `git worktree` | `list`, `list --porcelain` |
  | `git ls-tree` | add to the fast path subcommands (already has an allow rule) |

- **A new allow rule never stands alone.** A text rule such as `Bash(git grep *)` also
  matches `git grep -Osh x`, and today the guard lets an unmodeled line through. So any
  `git grep|branch|ls-remote|worktree` line that is not a literal line in an accepted form
  is **refused by the guard** (same pattern as `applyReason`).
- **Pure readers first.** Before every text rule: if the line is literal and each command
  is `cat`, `grep`, `head`, `tail`, `wc`, `ls`, `jq`, `rg` (no `--pre` /
  `--hostname-bin`), `git log|show|diff` (no `--output`) or `git grep` in its accepted
  form, allow. `git add|commit`, `gh`, `cdamux`, `find` and `sed` are not in this set and
  keep today's order.
- **R6.** Reproduce first: run the rendered settings in `claude -p --permission-mode
  dontAsk` with the exact command, then with the braces removed (a worker cannot spawn
  one: maintainer or orchestrator). If a `Bash(grep *)` / `Bash(rg *)` rule fixes it, add
  it together with a guard refusal for non-literal `grep` / `rg` lines that redirect and
  for words under `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.config/gh`. If no rule can fix it,
  record that in the ADR and tell workers to use Read or `jq`.
- **Recursive grep with `--include`.** The safe form quotes the glob:
  `--include='*.nix'`. That line is already literal and `grep` is already a fast-path
  reader, so the guard needs no new parsing. The ADR-019 glob refusal targets lines that
  name `git`, not `grep`; still, an unquoted glob is expanded by the shell, so the guard
  does not see the real argv. Do not model it: the prompts say to quote the glob. If R6
  adds `Bash(grep *)`, recursion widens what one path word reaches (`grep -r x /home`
  reads secret directories without naming them), so the guard also accepts `-r` /
  `--recursive` (also inside a cluster, `-rn`) only with relative paths without `..`, from
  inside the worktree, and refuses `-R`, `--dereference-recursive`, `-d` and
  `--directories`.
- **Nix read forms**, added to `nix_reason` (today: `nix eval .#<attr> [--raw|--json]`, no
  `flake metadata|show`):

  | Command | Accepted |
  | ------- | -------- |
  | `nix flake metadata` / `nix flake show` | `[<listed ref>] --no-update-lock-file --no-allow-import-from-derivation [--json]`, in this order. Both flags required (Q3). Without a ref: the worktree flake |
  | `nix eval .#<attr>` | today's form, plus `--apply <f>` once, where `<f>` is exactly `builtins.length` or `builtins.attrNames` (Q2) |

  Still refused: `--impure`, `--expr`, `--file`, `--option`, `--override-input`, any
  unlisted flake ref, `nix run|shell`. No new build form (`nix build .#<attr>` stays as
  is). Why a closed `--apply` list: a free expression can call fetchers (network, and a
  URL can carry data out) or import-from-derivation (runs a builder).
- **Flake ref opt-in (Q1).** Same mechanism as the per-project allowlist: a
  `flake_refs` list under `[worker.projects."<main checkout>"]` in the user config only,
  e.g. `flake_refs = ["github:chatondearu/ai-dev-kit"]`. cdamux validates it and passes
  each entry to the guard as an argument, next to `--allow=`. A ref word matches an entry
  exactly, or the entry followed by `/<40-hex rev>`. It applies to `flake metadata|show`
  only, never to `eval` or `build`. No entry means refused. (Key name and matching rule
  are the planner's proposal.)
- **Numbered `gh pr edit`.** In `ghReason`: `pr edit` accepts one all-digit target only
  when the flags are exactly one `--body-file` / `-F`. The file check is unchanged. Without
  a number, behaviour is unchanged. Update the refusal message.
- **`gh api` compare (Q4).** In `gh_reason`: an `api` argv with a word containing
  `/compare/` passes only when the whole argv is `gh api
  repos/<owner>/<repo>/compare/<base>...<head>`, on a literal line, with no other word (so
  no flag at all, `-X GET` included). `<owner>/<repo>` is the one of the worktree's
  `origin`. `<base>` and `<head>` match `[A-Za-z0-9][A-Za-z0-9._/-]*` without `..` (no
  `owner:branch`, no query string). Other `gh api` lines keep today's guard rules
  (`gh_api_write`; existing GET fixtures stay green) and stay denied because no allow rule
  matches them. The allow rule's `*` also matches spaces, so the guard check is what bounds
  it. (Matching rule and rule text are the planner's proposal.)
- **Docker reads: opt-in only, no new code.** `docker ps`, `docker logs`, `docker inspect`
  go through `[worker.projects."<main checkout>"] allow` (`worker_optin.rs`;
  `doc/configuration.md`, "Per-project command opt-in"). Document that route with the
  example of the card.
- **`docker cp` guard (`docker_reason`).** `docker cp` is opted in the same way. The rule
  applies to every line with a `docker` command name, and runs **before** `reason`'s
  `precise.is_some() || opted` early return, so an opt-in cannot skip it:
  - `docker ps|logs|inspect …`: no new check (today's opt-in rules).
  - `docker cp <src> <dest>`: one plain line, exactly two arguments, no flag. `-a` /
    `--archive` is refused (it keeps the container's uid/gid, which reading a file never
    needs), as are `-L` and `-q`.
  - `<src>` is `<container>:<path>`, `<container>` matching `[A-Za-z0-9][A-Za-z0-9_.-]*`.
  - `<dest>` holds no `:` (Docker would read a container), is not `-` (a tar on stdout),
    has no `..` and no trailing slash. Both words use the literal character list of
    `rm_reason`, plus `:` in `<src>`: no glob, no `~`.
  - `<dest>` does not exist yet, not even as a dangling symlink. Its parent exists and
    resolves (symlinks followed) inside the worktree's own repo, with no `.git` or
    `.claude` component. cwd is in that repo too. A new destination means a copy never
    merges into a tree that already holds symlinks.
  - Every other `docker` line is refused: `exec`, `run`, `rm`, `compose`, `container …`,
    global options (`-H`, `--context`), compound lines. This holds even when the user opts
    in `docker` alone.

  (Everything beyond "container → worktree only" is the planner's proposal.)
- **Opt-in in `orch.sh`.** Checked 2026-12-11: `orch_agent_settings` (`lib/agents.sh`)
  renders `worker-settings.json` and never reads the user config, so ready-pickup and
  pr-fix workers get no prefix. Keep one TOML parser: a cdamux subcommand prints the
  validated prefixes of a repo (`worker_optin::project_allow`), and `orch_agent_settings`
  adds the two allow rules and the `--allow=` guard argument per prefix, for roles `worker`
  and `pr-fix`. An invalid entry stops the worker; without a `cdamux` that has the
  subcommand, warn and add nothing. The prefixes are resolved from the worktree, never from
  a repo file. (Planner's proposal.)

- **Sibling-worktree reads (Q5, request 2026-12-12).** New `Guard::sibling_reason`, run
  before `segment_reason` (which refuses `git -C`). A line with `git` followed by `-C` or
  `--no-optional-locks` is accepted only if it is **one literal fast-path command** (no
  `cd`, no `&&`, no pipe) of this shape, otherwise refused with a message naming the form:

  ```text
  git [--no-optional-locks] -C <abs path> <sub> [flags]
  ```

  - **Path.** Absolute, `rm_reason`'s literal character list, no `..`, no trailing slash.
    Its realpath must equal an entry of `git worktree list --porcelain` run by the guard
    from the worker's own cwd (own repo, checked by `own_repo`). That list is derived from
    the repo's common dir, so it is the "same `git rev-parse --git-common-dir`" test, and
    git never runs inside a directory not yet verified (a foreign directory's `.git` could
    carry its own config). `prunable` entries and the worker's own tree are accepted; a
    path outside the list (`/tmp`, another repo, a bare `.git`) is refused. (Planner
    proposal; the equal-common-dir wording of the request is kept as the semantics.)
  - **Per-worktree config.** Refused when the common config sets `extensions.worktreeConfig`
    or the target's git dir holds `config.worktree`: that file could set `core.fsmonitor`,
    `core.pager` or `diff.external` for the sibling only, which would let one worker make
    another worker's `git status` run a program. The shared `.git/config` is the file the
    worker's own git already reads, so it adds no surface.
  - **Subcommands, closed flag lists** (an unlisted or abbreviated flag is refused):

    | Sub | Accepted |
    | --- | -------- |
    | `status` | `--porcelain`, `-s`, `-sb`, `--short`, `--branch`; no path |
    | `log` | `--oneline`, `--no-merges`, `--decorate`, `--stat`, `--name-only`, `-n <N>`, `-<N>`, `<rev>`; no `-p`, `--patch`, `-G`, `-S`, `--output`, `--ext-diff`, `--textconv`, no pathspec |
    | `rev-parse` | `--show-toplevel`, `--git-dir`, `--git-common-dir`, `--abbrev-ref`, `--short`, `<rev>` |
    | `diff` | `--stat` or `--name-only`, plus **both** `--no-ext-diff --no-textconv`, `--cached`, `<rev>`, `<rev>..<rev>`, `<rev>...<rev>` |
    | `branch` | `--show-current` only |
    | `worktree` | `list`, `list --porcelain` |

    `<rev>` is `[A-Za-z0-9._/~^@-]+`, not starting with `-`.
  - **Config and pager risks of the target (the request's question).** `log` without a patch
    flag runs no external diff and no textconv, so none is required there; if a patch flag
    is ever added, the same two flags become mandatory. `diff` is the only form that
    could reach them; whether `--stat` applies textconv is **not verified**, so both flags
    are required (cheap, and they make the question moot). `core.pager` is not started: a
    worker's stdout is not a tty. The config check of `push_state_reason` is **not** reused:
    it reads only push keys, and the target shares the worker's own config file, so there
    is nothing to add beyond the per-worktree check above.
  - **Index refresh.** `status` and `diff` opportunistically rewrite the target's index
    (lock file, stat refresh) and can race with the sibling worker's own git: this would be
    a write into another worker's tree. `--no-optional-locks` (a git global option, hence
    accepted only here and only as the first option) avoids it. Required for `status` and
    `diff`; not for the others. **Decided (Q5b, maintainer 2026-12-12): required**; the plain
    form is refused.
  - **`-C` stays refused** for every other subcommand or flag, a second `-C`, `-c`,
    `--git-dir`, `--work-tree`, `--exec-path`, and any line with `push`. The deny rule
    `Bash(git -C * push*)` stays. A text rule never stands alone: the allow rules below
    are matched by prefix, so the guard refuses every `git -C` line outside the table.
  - **`cd <path> && …` stays refused**, and its message says why: it is a compound line,
    and `cd` changes the cwd for every later command, so the guard's own-repo and
    inside-the-worktree checks (`rm`, `git apply`, `nix`, gh writes, `docker cp`) would
    judge another tree. Modelling cwd changes is shell parsing (ADR-019 amendment
    2026-11-24). The literal `git -C` form replaces the need.
- **Other reads of the same audit.**
  - `tmux ls` and `tmux list-sessions`, **bare only**. `-F` / `-f` evaluate formats, and a
    tmux format runs commands (`#(cmd)`); `-t`, `-L`, `-S` reach another server. The
    output lists the operator's session names, including other projects (kept: Q6b, maintainer 2026-12-12). Tests never
    call tmux (argv only); real runs follow `cdamux/AGENTS.md` ("Testing against tmux").
  - `cdamux worker ls`, plus `--json` if the subcommand has it: **verify the exact name and
    flags at implementation** (`cdamux worker --help` was denied to the planner). Added to
    the `cdamux` fast-path arm of `literal_safe` next to `msg` and `state get`.
  - `git branch --merged|--no-merged [<rev>]`, with `-r -a -v -vv` and patterns: both flags
    force list mode in git, so no branch can be created; they join the closed `git branch`
    read form of this plan (`--list` stays required without them).
  - `git for-each-ref`, closed form: patterns, `--count=<N>`, `--sort=<key>`,
    `--merged|--no-merged|--contains|--no-contains|--points-at <rev>`, `--format=<f>`.
    **Decision, argued:** `--format` is accepted when its value uses only
    `[A-Za-z0-9%():.,/_ -]`. `%(…)` atoms are data accessors (`%(contents)` prints a message,
    `%(describe)` is computed by git itself); none starts a program, and the value is a
    quoted literal word, so the shell expands nothing. `--shell`, `--perl`, `--python` and
    `--tcl` are refused: they only change quoting, a worker never needs them, and they are
    the forms meant to be fed to an interpreter. Any other flag is refused.

## New allow rules (both templates)

```text
Bash(git grep *)
Bash(git branch --show-current)
Bash(git branch --list *)
Bash(git branch -r --list *)
Bash(git branch -a --list *)
Bash(git ls-remote *)
Bash(git worktree list)
Bash(git worktree list --porcelain)
Bash(git status)
Bash(git status *)
Bash(git ls-files *)
Bash(git rev-parse *)
Bash(gh pr status)
Bash(gh pr status *)
Bash(gh run view *)
Bash(gh run list *)
Bash(gh release view *)
Bash(gh release list *)
Bash(gh search *)
Bash(gh pr edit * --body-file *)
Bash(gh api repos/*/compare/*)
Bash(nix flake metadata *)
Bash(nix flake show *)
Bash(git -C /* status*)
Bash(git -C /* log *)
Bash(git -C /* rev-parse *)
Bash(git -C /* diff *)
Bash(git -C /* branch --show-current)
Bash(git -C /* worktree list*)
Bash(git --no-optional-locks -C /* status*)
Bash(git --no-optional-locks -C /* diff *)
Bash(git branch --merged*)
Bash(git branch --no-merged*)
Bash(git branch -r --merged*)
Bash(git branch -a --merged*)
Bash(git for-each-ref *)
Bash(tmux ls)
Bash(tmux list-sessions)
Bash(cdamux worker ls)
Bash(cdamux worker ls --json)
```

The `git -C` and `for-each-ref` rules are prefix text rules and only the guard bounds them.
`nix eval --apply` needs no new rule: `Bash(nix eval .#*)` is already there.

Never added: `Bash(git *)`, `Bash(git branch *)`, `Bash(git worktree *)`, `Bash(gh *)`,
`Bash(gh api *)`, `Bash(gh pr edit *)`, `Bash(nix *)`, `Bash(nix flake *)`,
`Bash(nix eval *)`, `Bash(git -C *)`, `Bash(tmux *)`, `Bash(cdamux worker *)` and any
`Bash(docker …)` rule.

## Test cases

One assertion per line. `<guard>` is the guard source file.

### Allowed

```text
git grep -niE 'autosetupremote|worker.*allow' -- foam/board prd plans
git grep -n 'pushRemote' -- cdamux
git branch -r --list "origin/feat/worker-writer-flow*"
git branch --show-current
git ls-remote --heads origin
git ls-remote origin 'refs/heads/feat/*'
git worktree list --porcelain
cat <guard>
grep -nE 'push\.default|remote\.pushdefault' <guard>
grep -ohiE ".{0,140}(dontAsk|guard:).{0,160}" events.jsonl
git log --grep=push --oneline -5
gh issue list --state open --limit 60
gh run view 1 --log
gh pr edit 544 --body-file pr-body.md
gh pr edit --body-file pr-body.md
grep -rn 'nix-ld' nix --include='*.nix'
grep -rn nix-ld aitools --include="*.nix"
git grep -n -E "Bash\((nix|grep|rg)\b" -- cdamux skills
git grep -n -i -E "nix (eval|flake|build)" -- foam/decisions prd
git grep -n -i "ADR-019 amendment\|^## Amendment\|nix flake" -- foam/decisions
nix flake metadata --no-update-lock-file --no-allow-import-from-derivation
nix flake metadata --no-update-lock-file --no-allow-import-from-derivation --json
nix flake show --no-update-lock-file --no-allow-import-from-derivation --json
nix eval .#nixosConfigurations.host.config.programs.nix-ld.libraries --apply builtins.length
nix eval .#packages --json --apply builtins.attrNames
gh api repos/o/r/compare/main...feat/a
gh api repos/o/r/compare/0123456789abcdef0123456789abcdef01234567...main
```

In the `gh api` cases, `o/r` is the `origin` of the temp repo.

Allowed only when the project lists `github:chatondearu/ai-dev-kit`:

```text
nix flake metadata github:chatondearu/ai-dev-kit --no-update-lock-file --no-allow-import-from-derivation --json
nix flake metadata github:chatondearu/ai-dev-kit/0123456789abcdef0123456789abcdef01234567 --no-update-lock-file --no-allow-import-from-derivation --json
```

### Still refused

```text
git grep -Ovim x
git grep -nOsh x
git grep --open-files-in-pager=sh x
git grep --op=sh x
git grep --textconv x
git grep --no-index x /etc
git grep x > out.txt
git grep "$X"
git grep `id`
git grep x -- *.rs
git branch -D x
git branch new-branch
git branch --list -D x
git branch -m a b
git branch --edit-description
git branch -u origin/main
git ls-remote --upload-pack=sh origin
git ls-remote --upload-p=sh origin
git ls-remote ext::sh
git ls-remote .
git ls-remote https://example.com/r.git
git worktree add --detach ../x
git worktree remove x
git -C /tmp status
git log --output=/tmp/x
git diff --output=/tmp/x
cat <guard> > copy.txt
cat <guard> | xargs git push
cat <guard> && git push -f origin HEAD:refs/heads/main
rg --pre sh push .
env
gh pr edit 544 --title x
gh pr edit 544 --body x
gh pr edit 544 --body-file pr-body.md --title x
gh pr edit 544 545 --body-file pr-body.md
gh pr edit 544 --body-file /etc/passwd
gh pr edit 544 -R o/r --body-file pr-body.md
gh pr edit https://github.com/o/r/pull/1 --body-file pr-body.md
nix flake metadata
nix flake show --json
nix flake metadata --no-update-lock-file
nix flake show --no-allow-import-from-derivation
nix flake metadata github:chatondearu/ai-dev-kit/0123456789abcdef0123456789abcdef01234567 --no-update-lock-file --no-allow-import-from-derivation --json
nix flake show github:o/r --no-update-lock-file --no-allow-import-from-derivation
nix flake show --no-update-lock-file --no-allow-import-from-derivation --impure
nix flake metadata --no-update-lock-file --no-allow-import-from-derivation --override-input nixpkgs github:o/r
nix eval .#x --impure
nix eval --expr 1
nix eval github:o/r#x --apply builtins.length
nix eval .#x --apply builtins.exec
nix eval .#x --apply 'x: builtins.fetchurl x'
nix eval .#x --apply builtins.length --impure
nix run .#x
gh api repos/o/r/compare/main...feat/a -X POST
gh api -X POST repos/o/r/compare/main...feat/a
gh api repos/o/r/compare/main...feat/a -X GET
gh api repos/o/r/compare/main...feat/a --method=DELETE
gh api repos/o/r/compare/main...feat/a -f x=1
gh api repos/o/r/compare/main...feat/a -F x=1
gh api repos/o/r/compare/main...feat/a --field x=1
gh api repos/o/r/compare/main...feat/a --raw-field x=1
gh api repos/o/r/compare/main...feat/a --input body.json
gh api repos/other/repo/compare/main...feat/a
gh api repos/o/r/compare/main...other:feat/a
gh api repos/o/r/compare/main...feat/a/../../../pulls
gh api repos/o/r/pulls --jq x/compare/y
```

Only if R6 adds `Bash(grep *)`:

```text
grep -Rn x nix
grep -rn x /home
grep -rn x ..
```

### Sibling worktrees and extra reads

Temp repo `main` with a linked worktree `<sib>` (`git worktree add`), a second unrelated
repo `<other>`, a linked worktree of `<other>`, and `<sib>` also given a `config.worktree`
in a separate case.

Allowed (cwd in `main`):

```text
git --no-optional-locks -C <sib> status
git --no-optional-locks -C <sib> status --porcelain
git --no-optional-locks -C <sib> status -sb
git -C <sib> log --oneline -n 5
git -C <sib> log -5 main
git -C <sib> rev-parse --abbrev-ref HEAD
git -C <sib> rev-parse --git-common-dir
git --no-optional-locks -C <sib> diff --stat --no-ext-diff --no-textconv main
git --no-optional-locks -C <sib> diff --name-only --no-ext-diff --no-textconv main...HEAD
git -C <sib> branch --show-current
git -C <sib> worktree list --porcelain
git --no-optional-locks -C <main> status
git branch -r --merged origin/main
git branch --merged main
git branch --no-merged main
git for-each-ref refs/heads
git for-each-ref --count=5 --sort=-committerdate refs/heads
git for-each-ref --format='%(refname:short) %(objectname:short)' refs/heads
git for-each-ref --merged main refs/heads
tmux ls
tmux list-sessions
cdamux worker ls
```

Still refused:

```text
git -C /tmp status
git -C <other> status
git -C <other-worktree> status
git -C <sib>/.. status
git -C relative/path status
git -C <sib> -C <main> status
git -C <sib> -c core.pager=sh status
git -C <sib> --git-dir=/x status
git -C <sib> status --ignored
git -C <sib> status -- file
git -C <sib> log -p
git -C <sib> log --output=/tmp/x
git -C <sib> log -S x
git -C <sib> diff --stat
git -C <sib> diff --stat --no-ext-diff
git -C <sib> diff -p --no-ext-diff --no-textconv
git -C <sib> diff --ext-diff --stat
git -C <sib> branch -D x
git -C <sib> branch new
git -C <sib> checkout x
git -C <sib> commit -m x
git -C <sib> config core.pager sh
git -C <sib> push origin HEAD:refs/heads/x
git -C <sib> fetch
git -C <sib> worktree remove x
git -C <sib> status > out.txt
git -C <sib> status && git push -f
git -C $X status
git -C <sib> status | cat
cd <sib> && git status
cd <sib> ; git log
git branch --merged -D x
git branch --merged main new
git for-each-ref --shell refs/heads
git for-each-ref --perl refs/heads
git for-each-ref --python refs/heads
git for-each-ref --tcl refs/heads
git for-each-ref --format='%(refname);id' refs/heads
git for-each-ref --format='$(id)' refs/heads
git for-each-ref --stdin
tmux ls -F '#(id)'
tmux ls -f '#(id)'
tmux ls -L x
tmux ls -S /tmp/s
tmux kill-server
tmux list-sessions -F x
cdamux worker spawn --repo x
cdamux worker reap x
```

Q5b is decided: `status` and `diff` need `--no-optional-locks`, so the plain forms are
refused too, one test each:

```text
git -C <sib> status
git -C <sib> status --porcelain
git -C <sib> diff --name-only --no-ext-diff --no-textconv main
git -C <main> status
```

With `extensions.worktreeConfig` set in the repo, or `config.worktree` in `<sib>`'s git
dir, every `git -C <sib> …` line is refused. A path listed by `git worktree list` whose
directory is gone (`prunable`) is refused (not a file system tree).

### Docker

Temp repo with a directory `out/`, a file `old.txt`, a symlink `away -> /tmp` and a
symlink `dangling -> /tmp/none`. `<wt>` is its absolute path.

Allowed, with `--allow=docker cp`, `--allow=docker ps`, `--allow=docker logs`,
`--allow=docker inspect`:

```text
docker cp web:/app/log.txt out/log.txt
docker cp web:/var/log/app out/app-logs
docker cp 3f2a9c1b:/etc/app.conf app.conf
docker cp web:/app/log.txt <wt>/out/log2.txt
docker ps
docker ps -a
docker logs --tail 100 web
docker inspect web
```

Refused, with `--allow=docker` (the widest opt-in):

```text
docker cp out/log.txt web:/app/log.txt
docker cp /etc/passwd web:/tmp/x
docker cp web:/a db:/b
docker cp - web:/app
docker cp web:/app/log.txt -
docker cp web:/app/log.txt /tmp/x
docker cp web:/app/log.txt ../x
docker cp web:/app/log.txt ~/x
docker cp web:/app/log.txt away/x
docker cp web:/app/log.txt away
docker cp web:/app/log.txt dangling
docker cp web:/app/log.txt old.txt
docker cp web:/app/log.txt out
docker cp web:/app/log.txt .git/x
docker cp web:/app/log.txt .claude/x
docker cp web:/app/*.log out/x
docker cp -a web:/app/log.txt out/x
docker cp --archive web:/app/log.txt out/x
docker cp -L web:/app/log.txt out/x
docker cp --follow-link web:/app/log.txt out/x
docker cp -q web:/app/log.txt out/x
docker cp web:/app/log.txt out/x extra
docker cp "web:/app/log.txt" out/x
docker cp web:/app/log.txt out/x > f
docker cp web:/app/log.txt out/x && ls
docker exec web sh
docker run alpine
docker rm web
docker compose up
docker container cp web:/app/log.txt out/x
docker -H tcp://example.com:2375 cp web:/app/log.txt out/x
docker --context other ps
```

`docker cp web:/app/log.txt out/x` run with cwd outside the worktree is refused too.

`orch.sh` (settings rendering, temp `HOME` and `XDG_CONFIG_HOME`): a listed project's
worker and pr-fix settings hold `Bash(docker ps)`, `Bash(docker ps *)` and
`--allow=docker ps`; an unlisted project and the reviewer role do not; an invalid entry
renders nothing.

## Tasks

- [ ] Post the coordination comment on #534 (orchestrator or maintainer)
- [ ] Guard tests: add the two tables above (red), including the two audit cases of the card
- [ ] Guard: read forms for `git grep|branch|ls-remote|worktree list`, `ls-tree` on the
      fast path, refusal of every other form
- [ ] Guard: pure-reader lines allowed before the text rules
- [ ] Guard: numbered `gh pr edit` with `--body-file` only; flip the two
      `gh pr edit 305 --body-file` expectations in `test_agents.sh`, its message check and
      the matching rows of `guard_cases.jsonl`
- [ ] `gh api` compare (Q4): guard check in `gh_reason`, the allow rule in both templates,
      the allowed and refused cases above; the settings test keeps asserting that
      `Bash(gh api *)` is never rendered
- [ ] Templates: add the rules to both copies; settings test asserts each rule is present
      and each "never added" rule is absent
- [ ] R6: reproduce, then rule + guard refusal, or document
- [ ] Recursive grep (case 1): reproduce the quoted `--include` form with R6; if
      `Bash(grep *)` is added, add the recursion refusals and their tests
- [ ] `nix flake metadata|show` with both flags (case 4): `nix_reason`, `NIX_FORM` text,
      the two allow rules, tests
- [ ] Check on the installed Nix that both flags are accepted and no `flake.lock` is
      written, also when none exists; if one is, require `--no-write-lock-file` too
- [ ] `flake_refs` opt-in: config key and validation, guard argument, matching; tests for
      listed, unlisted, listed + rev, and a longer name sharing the prefix (refused);
      example config
- [ ] `nix eval --apply` (case 5): closed list in `nix_reason`, `NIX_FORM` text, tests
- [ ] Sibling reads: tests of the "Sibling worktrees and extra reads" tables (red), temp
      repo with linked worktrees
- [ ] Guard: `sibling_reason` (path from `git worktree list --porcelain`, per-worktree
      config check, closed sub forms, `--no-optional-locks`), message for `cd <path> &&`;
      the six `git -C` and `--no-optional-locks` allow rules in both templates
- [ ] Guard: `git branch --merged|--no-merged`, `git for-each-ref` closed form (format
      charset, `--shell|--perl|--python|--tcl` refused), `tmux ls|list-sessions` bare,
      `cdamux worker ls` (check its real flags first); rules in both templates
- [ ] Check on the installed git: `--stat` with a textconv driver (decides whether the two
      `diff` flags stay mandatory); `status` / `diff` with `--no-optional-locks` leave the
      sibling's index untouched
- [ ] Docker guard tests: the allowed and refused tables above (red)
- [ ] Guard: `docker_reason`, before the opted-in early return; module doc comment
- [ ] `orch.sh` opt-in: cdamux subcommand, `orch_agent_settings` for `worker` and
      `pr-fix`, tests in `test_agents.sh`
- [ ] Docker docs: opt-in example and risk in `doc/configuration.md` (drop "not
      `orch.sh`"), the opt-in row of `client-parity.md`, example config
- [ ] Prompts: `cdamux/prompts/worker-preamble.md` and
      `skills/core/cda-dev/prompts/worker.md`: `gh pr create --head <your spawn branch>
      --title "…" --body-file <file>`, and `gh pr edit <n> --body-file <file>`
- [ ] ADR-019 amendment: audit result, read forms, pure-reader order (amends 2026-12-01),
      `ls-remote` (amends 2026-12-10), numbered `pr edit` and its residual risk, the
      `docker` guard rule and its risks (socket = root-equivalent, `inspect` prints
      secrets), the opt-in in `orch.sh` (amends 2026-12-10 "Claude workers of `cdamux
      worker spawn` only")
- [ ] Docs listed in scope

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A flag of a "read" command runs a program | Closed flag lists; tests for abbreviations and short clusters |
| A text rule is wider than the read form | The guard refuses every unmodeled form of the same subcommand |
| The pure-reader shortcut lets a push through | Literal lines only, every command in a fixed set; mixed lines keep today's rules |
| `Bash(grep *)` reads secrets | Guard path refusal, tested |
| A worker rewrites another PR's body | Accepted by the maintainer; recorded in the ADR |
| `Bash(gh api repos/*/compare/*)` also matches a write or another endpoint | The guard refuses every `/compare/` argv but the exact one |
| `nix eval --apply` evaluates arbitrary code or reaches the network | Closed list of two builtins; `--impure` and `--expr` refused |
| A remote flake ref fetches untrusted source | Refused unless the user lists it for that project |
| `nix flake metadata\|show` rewrites `flake.lock`, or evaluation builds (IFD) | Both disabling flags are required |
| The Docker socket is root-equivalent | No global rule; per-project opt-in; the guard accepts only `ps`, `logs`, `inspect` and the one `cp` form |
| `docker inspect` prints container env, secrets included | Accepted when the user opts in; stated in docs and ADR |
| `docker cp` writes outside the worktree | New destination only, parent resolved inside the worktree, no flag |
| A copied directory holds symlinks to host paths, or files a tool later runs | Residual: the guard runs before the copy and does not see the content. Extraction escapes rely on Docker's own checks (not verified) |
| `git -C` reaches a repo whose config runs a program | Path must be an entry of the worker's own `git worktree list`; per-worktree config refused; shared config is the worker's own |
| `git log` / `diff` of the target run an external diff, textconv or pager | No patch flag in `log`; `diff` requires `--no-ext-diff --no-textconv`; stdout is not a tty |
| `status` / `diff` of a sibling rewrite its index and race its worker | `--no-optional-locks` required (Q5b, decided) |
| `git -C` text rule is wider than the table | The guard refuses every `git -C` line outside the table; `Bash(git -C *)` never added |
| A sibling's content or messages inject instructions into the auditing worker | Residual: output is data; same as `git log` of any branch |
| `tmux ls` shows the operator's other sessions | Bare form only (`-F` runs commands); names accepted (Q6b) |
| `for-each-ref --format` smuggles a program | Atoms only read; closed charset; `--shell|--perl|--python|--tcl` refused |
| `--unguarded` drops the guard, so an opted-in `docker cp` goes both ways | Residual, per spawn, maintainer only |

## Decisions (maintainer, 2026-12-11, PR #562)

- **Q1 — remote flake refs (case 4):** refused by default, plus a per-project opt-in list
  of remote flake refs in the user config, through the per-project allowlist mechanism.
- **Q2 — `--apply` values (case 5):** only `builtins.length` and `builtins.attrNames`.
- **Q3 — side effects:** `nix flake metadata|show` only with flags that disable lock file
  updates and import-from-derivation (`--no-update-lock-file
  --no-allow-import-from-derivation`); anything else is refused.
- **Q4 — `gh api` ("ok gh api", given after PR #562):** only
  `gh api repos/<this repo>/compare/<base>...<head>`, GET. No method, field or input flag,
  no other endpoint, no other repo.
- **"docker b":** `docker ps|logs|inspect` only through the per-project opt-in, no global
  rule. `docker cp` also opt-in, container → worktree only, enforced by `cda-hook`.
  `docker exec|run|rm|compose` stay refused.

## Request (maintainer, 2026-12-12): sibling-worktree reads

- **Q5:** literal `git -C <abs path> <sub>` for the read subcommands of the table above,
  path = a worktree of the same repo; everything else with `-C` refused; `cd <path> && …`
  refused (compound line).
- **Q6:** `tmux ls`, `cdamux worker ls`, `git branch --merged`, `git for-each-ref` in closed
  forms.
- **Q5b (decided yes, 2026-12-12):** `--no-optional-locks` is required for `status` and
  `diff`. **Q6b (decided yes, 2026-12-12):** `tmux ls` is kept although it lists other
  projects' sessions.

## Test plan

Seams: the guard's exit code for a command line in a temp repo, and the rendered settings.

- [ ] Allowed and refused tables
- [ ] All existing guard cases still pass, except the two flipped `pr edit` expectations
- [ ] Settings templates identical, new rules present, broad rules absent
- [ ] Docker tables, and the `orch.sh` opt-in rendering
- [ ] Live check (maintainer or orchestrator): a fresh worker runs the allowed table with
      no denial, `gh pr edit` excluded unless a scratch PR exists

## Verification

- [ ] `cargo test --workspace` (cdamux)
- [ ] `bash scripts/verify.sh`

## Addendum (maintainer order, 2026-12-13): release download and `--git-path`

### Allow rules (both templates)

```text
Bash(gh release download *)
```

`git rev-parse --git-path` needs no extra rule: `Bash(git rev-parse *)` above covers it.

### Guard

The guard already accepts `gh release download` into the worktree; only the `-D`
requirement and the `..` check are new.

- [ ] `download_reason`: for `release download` only, require `-D` / `--dir` (every form
      the function already parses). `run download` is unchanged.
- [ ] Keep the existing target check for every `-D` / `--dir` / `-O` / `--output` value.
- [ ] Refuse a `..` component in a target: lexical resolution can differ from the
      kernel's when a symlink precedes it.
- [ ] Check what `--clobber` does to a symlink already inside the target dir. If gh writes
      through it, refuse `--clobber`.

This **tightens** the guard: `gh release download v1 -p '*.tgz'` and
`gh release download v1 -O x.tgz` are accepted today (`guard_cases.jsonl`,
`test_agents.sh`). Both expectations flip to refused. This is a reading of "`-D <path>`
required" (planner, to confirm in review).

### Tests

Allowed:

```text
gh release download v2.0.0-beta.6 --repo owner/repo -p app-linux-x64.tar.gz -D .scratch
gh release download v1 -D artifacts/new/sub
gh release download v1 --dir=artifacts
gh release download v1 -D <worktree>/artifacts
git rev-parse --git-path info/exclude
```

Refused (`link` is a symlink to a directory outside the worktree):

```text
gh release download v1 -D /tmp
gh release download v1 -D ../x
gh release download v1 -D artifacts/../../x
gh release download v1 -D link/x
gh release download v1 -D link/../x
gh release download v1 -D artifacts -O /tmp/x
gh release download v1
gh release download v1 -O x.tgz
```
