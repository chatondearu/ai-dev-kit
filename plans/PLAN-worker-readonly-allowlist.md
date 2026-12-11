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
```

`nix eval --apply` needs no new rule: `Bash(nix eval .#*)` is already there.

Never added: `Bash(git *)`, `Bash(git branch *)`, `Bash(git worktree *)`, `Bash(gh *)`,
`Bash(gh api *)`, `Bash(gh pr edit *)`, `Bash(nix *)`, `Bash(nix flake *)`,
`Bash(nix eval *)`, and any `Bash(docker …)` rule.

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
