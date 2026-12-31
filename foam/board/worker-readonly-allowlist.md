---
title: "fix(cdamux): workers run read-only commands unattended (allowlist audit)"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [534, worker-flow-parity]
---

**Decision (maintainer, 2026-12-31): option B** (options at the end of this card). Only false
refusals of reads and messages are fixed; no new write form. This is slice 1.14 of the
[[../plans/PLAN-factory-throughput|factory plan]] (D3), tier `large`, one small PR.

- **In scope:** the read-only lines of Acceptance below; a push is judged by the command, not
  by a word in an argument of `grep`, `cat`, `git log` or `cdamux msg`; `=` in a quoted
  pattern; and a refusal shows the accepted form.
- **Dropped, do not implement:** the Acceptance lines on `docker cp`, `gh pr edit`,
  `gh pr create --head` prompts and `gh release download`, plus `git rebase --continue`,
  `git reset --soft` and `env VAR=…`. The sandbox replaces them.

## Goal

A default worker reads the repo and GitHub state with no denial, edits a PR body by
number, and its prompts tell `gh pr create` to pass `--head <own>`, without letting any
new command write or run another program. One opt-in exception writes: `docker cp` from a
container into the worktree (decision "docker b" below).

Plan: [[../plans/PLAN-worker-readonly-allowlist|PLAN]] · PRD: [[../prd/PRD-worker-readonly-allowlist|PRD]]

## Dependency

PR #542 (card 534) is merged: the guard is the Rust `cda-hook`. Write the rules in
`cdamux/crates/cda-hook/src/push_guard.rs`.

**Round 2 (2026-12-11):** also lands after [[worker-flow-parity]] (same guard, templates and
prompts). That card delivers `Bash(gh run view *)` (drop it from this plan) and, by
maintainer decision, replaces K6: `--body-file` is also accepted under `/tmp` and
`$CDAMUX_HOME`. Pipes and compound reads stay here.

**Comment required:** before coding, post on #534 that this card edits `push_guard.rs` and
its fixtures. The worker allowlist has no `gh issue comment` rule, so the orchestrator or
the maintainer posts it.

## Audit cases from the planning run (2026-12-10)

Both are read-only and were denied to the worker that planned this card. Both must be
allowed by this card.

1. `cat cdamux/config/worker-push-guard.mjs`
   Guard: "a push must be one plain line" (the file name holds the word).
2. `grep -ohiE ".{0,140}(don.t ask mode|dontAsk|guard:|permission denied|was denied|denied:|refusé).{0,160}" <events.1.jsonl> <events.jsonl>`
   Claude Code: "Permission to use Bash has been denied because Claude Code is running in
   don't ask mode". Cause not verified (suspect: the `{0,140}` braces).

The full audit is in the PRD.

## Audit cases from 2026-12-11

Reported by the global orchestrator (its other two cases, `git diff … | grep -E …` and
`git grep -n nix-ld`, are already covered by the plan). Numbers are the report's.

1. `grep -rn <pat> <dir> --include=*.nix`
4. `nix flake metadata github:chatondearu/ai-dev-kit/<rev> --json`
   Remote flake ref, excluded on purpose by `NIX_FORM`: stays refused unless the project
   lists it (Q1).
5. `nix eval .#nixosConfigurations.<host>.config.programs.nix-ld.libraries --apply builtins.length`
   `nix eval .#<attr> [--raw|--json]` already runs: only `--apply` is missing.

Denied to the worker that added these cases (the quoted pattern names `nix` or `eval`):

```text
git grep -n -E "Bash\((nix|grep|rg)\b" -- cdamux skills
git grep -n -i -E "nix (eval|flake|build)" -- foam/decisions/ADR-019-worker-permission-boundary.md prd/PRD-worker-readonly-allowlist.md
git grep -n -i "ADR-019 amendment\|^## Amendment\|nix flake" -- foam/decisions/ADR-019-worker-permission-boundary.md
```

## Decisions (maintainer, 2026-12-11, PR #562)

- **Q1 — remote flake refs:** refused by default. A project can opt in to listed refs in
  the user config, through the per-project allowlist mechanism.
- **Q2 — `nix eval --apply`:** only `builtins.length` and `builtins.attrNames`.
- **Q3 — `nix flake metadata|show`:** only with the flags that disable lock file updates
  and import-from-derivation; any other form is refused.

## Decision (maintainer, 2026-12-11): `gh api` compare

"ok gh api". Workers are denied `gh api repos/<owner>/<repo>/compare/<a>...<b>` although it
only reads.

- **Q4:** allow `gh api repos/<this repo>/compare/<base>...<head>`, GET only. Still refused:
  any `-X` / `--method`, `-f` / `-F` / `--field` / `--raw-field`, `--input`, other
  endpoints, other repos. `Bash(gh api *)` is never rendered as an allow rule.

Every other `gh api` form stays a PRD non-goal.

## Decision (maintainer, 2026-12-11): "docker b"

- `docker ps`, `docker logs`, `docker inspect`: **not** in the global allowlist. The
  intended route is the existing per-project opt-in, with no new code:

  ```toml
  [worker.projects."~/dev/my-app"]
  allow = ["docker ps", "docker logs", "docker inspect", "docker cp"]
  ```

  Each is one plain line, so a quoted or braced `--format` stays refused.
- `docker cp`: per-project opt-in too, **container → worktree only**
  (`docker cp <container>:<path> <dest in the worker's worktree>`). A prefix cannot
  enforce a direction, so `cda-hook` gets a guard rule.
- Still refused: host or worktree → container, a destination outside the worktree (symlinks
  resolved), `docker exec|run|rm|compose …`.
- Planner decisions, details in the plan: no `docker cp` flag at all (`-a` / `--archive`
  included); the destination must not exist yet and is never under `.git` or `.claude`;
  every other `docker` subcommand is refused even if `docker` alone is opted in.

**Risk:** access to the Docker socket is root-equivalent, and `docker inspect` prints a
container's environment, secrets included. Opting in is the user's call, per project. An
ADR-019 amendment records it at implementation.

**`orch.sh` check (read-only, 2026-12-11):** `orch.sh` workers (ready-pickup, pr-fix) do
**not** honour `[worker.projects]`. `orch_agent_settings`
(`skills/core/cda-dev/scripts/lib/agents.sh`) renders the template and never reads the user
config; `doc/configuration.md` and `cdamux/docs/client-parity.md` say the same. Added to
this card's scope.

## Maintainer request (2026-12-12): sibling-worktree reads

Relayed by the global orchestrator. A neomind worker could not audit the sibling worktrees
of its repo: the guard refused `git -C <path> …` (git global option) and `cd <path> && …`
(compound line). Same audit also denied `tmux ls`, `cdamux worker ls`,
`git branch --merged` and `git for-each-ref`. Earlier decisions (docker b, `gh api`
compare, nix Q1-Q3) are untouched.

- **Q5 — `git -C <abs path> <sub>`:** allowed for the read subcommands only: `status`
  (`--porcelain|-s|-sb`), `log`, `rev-parse`, `diff --stat` / `diff --name-only`,
  `branch --show-current`, `worktree list`. The path must be a worktree of the **same
  repo** (same `git rev-parse --git-common-dir` as the worker's). Any other subcommand or
  flag with `-C` stays refused. `cd <path> && …` stays refused: a compound line, and the
  guard judges every later command against the wrong cwd.
- **Q6 — extra reads:** `tmux ls`, `cdamux worker ls`, `git branch --merged`,
  `git for-each-ref`, each in a closed form (details and arguments in the plan).
- **Q5b — decided yes (2026-12-12, PR #583):** `status` and `diff` on a sibling require
  `git --no-optional-locks -C …`; the plain form is refused.
- **Q6b — decided yes (2026-12-12, PR #583):** `tmux ls` stays allowed (bare form).
- **Planner proposals, to confirm:** (a) the same-repo check is "the realpath is an entry
  of the worker's own `git worktree list --porcelain`" (equivalent to equal common dir,
  and git never runs inside an unverified directory); (b) `--no-optional-locks` is needed because
  `status` and `diff` refresh the sibling's index; (c)
  `diff` needs `--no-ext-diff --no-textconv`, `log` takes no patch flag; (d) `tmux ls` bare
  only (`-F` runs `#(cmd)`); (e) `for-each-ref --format` accepted with a closed character
  set, `--shell|--perl|--python|--tcl` refused. Arguments in the plan.

## Acceptance

- [ ] `git -C <sibling worktree> status|log|rev-parse|diff --stat|diff --name-only|branch
      --show-current|worktree list` run in the listed forms; `-C` on a path that is not a
      worktree of the same repo, on any other subcommand or flag, or with `push`, is refused,
      one test each; `cd <path> && …` is still refused
- [ ] `tmux ls`, `cdamux worker ls`, `git branch --merged|--no-merged` and
      `git for-each-ref` run in their closed forms; every other form of each is refused
- [ ] Every command classified "allow" in the PRD runs; every "keep refused" case is
      still refused, one test each
- [ ] `gh pr edit <n> --body-file <file>` runs; any other flag with a number is refused
- [ ] Both worker prompts show `gh pr create --head <own branch>`
- [ ] `grep -rn <pat> <dir> --include='<glob>'` runs (glob quoted, `<dir>` in the worktree)
- [ ] `nix flake metadata|show --no-update-lock-file --no-allow-import-from-derivation
      [--json]` runs on the worktree flake; without both flags it is refused
- [ ] A remote flake ref is refused by default; it runs in those two commands only when
      the project lists it in the user config
- [ ] `nix eval .#<attr> --apply builtins.length|builtins.attrNames` runs; any other
      `--apply` value, `--impure` and `--expr` are refused
- [ ] The three denied `git grep` lines above run
- [ ] `gh api repos/<this repo>/compare/<base>...<head>` runs; with any flag, on another
      endpoint or on another repo it is refused, and `Bash(gh api *)` is in no template
- [ ] No `docker` rule is in either template; `docker ps|logs|inspect` run in a project
      that opts them in
- [ ] With `docker cp` opted in, `docker cp <container>:<path> <new path in the worktree>`
      runs
- [ ] Refused, one test each, even with `docker` opted in: copy to a container, destination
      outside the worktree or through a symlink, existing destination, any flag,
      `docker exec|run|rm|compose`
- [ ] `orch.sh` worker and pr-fix Claude workers get the project's `allow` prefixes, as
      `cdamux worker spawn` workers do
- [ ] ADR-019 amendment (Docker socket and `inspect` risks included) and docs updated;
      `bash scripts/verify.sh` green

## gh release download + git rev-parse --git-path (maintainer order 2026-12-13)

**Evidence:** a worker on host `neonix` (another project) was denied both commands below.
The maintainer unblocked it by hand, then ordered this change.

```text
gh release download v2.0.0-beta.6 --repo chatondearu/fluffmind -p fluffmind-linux-x64.tar.gz -D .scratch-fm
git rev-parse --git-path info/exclude
```

**Order:**

- `gh release download` is allowed **only** with an output dir inside the worktree:
  `-D <path>` is required, and the path is resolved and checked to be under the worktree
  root. Any `--repo` and any `-p` pattern are allowed.
- Refused: an absolute path outside the worktree, a `..` escape, a symlink that leads out,
  and any form without `-D` that could write elsewhere.
- `--clobber` and `--archive` are refused only when they would write outside the worktree.
- `git rev-parse --git-path <name>` is a read-only git form: it prints a path and writes
  nothing.

**Finding (2026-12-13):** the guard already accepts both commands (downloads through
`download_reason`, ADR-019 amendment; `rev-parse` as a fast-path read). Only the rendered
settings allow rules are missing: neither `worker-settings.json` template names them (the
likely cause of the denial, not reproduced). The fix is therefore scoped to the allow rules
plus the "`-D` inside the worktree" check.

**Acceptance (added):**

- [ ] `gh release download <tag> [--repo <r>] [-p <pat>] -D <dir in the worktree>` runs
      (relative and absolute inside the worktree, `--dir=` form), one test each
- [ ] Refused, one test each: absolute dir outside the worktree, `..` escape, symlink
      pointing out, no `-D`
- [ ] `git rev-parse --git-path <name>` runs, one test

## Seen again (2026-12-14)

`gh pr edit <n>` (a number) was denied and cost a round trip. Still this
card's `gh pr edit <n> --body-file <file>` acceptance; do not widen it.
Other denials from that run: [[orch-prfix-and-guard-gaps]] item 5.

## Seen again (2026-12-22/23): input for the pending decision

Field report from a consumer project plus this repo's workers, text guard of cdamux 0.1.0. Causes read in `push_guard.rs` and `worker-settings.json`.

| Denied | Cause | Reproduced |
| ------ | ----- | ---------- |
| `grep` or `git log` whose pattern or file name holds the guarded word | Any line holding "push" is judged as a push, before the literal read path | yes, 3 reads |
| `cdamux msg send` whose text holds such a word | Same rule | reported |
| `grep` with `=` in the pattern | Off the literal path, the line is split on `;&\|(){}` even inside quotes, and a part starting with `NAME=` is refused | from code |
| `git -c core.editor=true rebase --continue` | Git global options are refused; interactive workers get no `GIT_EDITOR`, so the plain form may open an editor | reported |
| `git reset --soft` | No allow rule | reported |
| `env VAR=1 cargo test` | Wrappers are refused | reported |
| `gh pr edit <N>` | Already in this card | reported |
| `gh label list`, `cdamux log --help`, `git check-ignore` | No allow rule | yes |

Options for the maintainer (**B chosen on 2026-12-31**, see the top of this card):

- **A. Drop this card.** The sandbox replaces the text guard, which stays for one release. First [[run-agents-sandbox-support]] and [[1036-sandbox-project-toolchain]] must land: until then some work can only run under the text guard.
- **B. Cut it to false positives on reads and messages.** Judge a push by the command, not by a word in an argument of `grep`, `cat`, `git log` or `cdamux msg`. Nothing new can write.
- **C. B plus closed write forms:** `git rebase --continue` with the editor disabled, `git reset --soft` on the own branch, a short `VAR=` list for `cargo test`. This widens the boundary: `git -c` and `env` can both run another program, so only exact forms.
- **D. Keep the guard, fix the prompts.** Every worker prompt lists the denied shapes and their replacements.
