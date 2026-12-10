# PLAN — worker read-only allowlist

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-readonly-allowlist|PRD worker read-only allowlist]]
- **Card**: [[../foam/board/worker-readonly-allowlist|worker-readonly-allowlist]] (blocked by 534)
- **Date**: 2026-12-10

## Summary

Allow the read-only commands the audit found denied, plus `gh pr edit <n> --body-file`,
and tell workers to pass `--head` to `gh pr create`.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] §3 | Both `worker-settings.json` templates identical |
| ADR-019 amendment 2026-11-24 | No shell parsing; a false positive is a refusal, never a pass |
| ADR-019 amendment 2026-12-01 | The literal fast path judges exact argvs; this plan extends it |
| ADR-019 amendment 2026-12-07 | Builds on the "allowlist gap audit"; keep its cases green |
| ADR-019 amendment 2026-12-08 | Codex and sandboxed clients read the same template: new rules reach them |

## Coordination with #534

PR #542 was open on 2026-12-10. This plan targets its layout:

- guard: `cdamux/crates/cda-hook/src/push_guard.rs`
- guard tests: `cdamux/crates/cda-hook/tests/guards.rs`, `tests/fixtures/guard_cases.jsonl`,
  and `skills/core/cda-dev/scripts/tests/test_agents.sh`

Check again before coding. If #542 was closed unmerged, apply the same rules to both
`worker-push-guard.mjs` copies. Function names below are those of the JS guard
(`literalSafe`, `literalCommands`, `reason`, `ghReason`); use their Rust equivalents.

PR #541 (card 530) also edits `cdamux/prompts/worker-preamble.md`: rebase on it.

## Scope

### In scope

Guard read forms, template allow rules, numbered `gh pr edit`, both worker prompts,
ADR-019 amendment, `doc/configuration.md`, `cdamux/docs/client-parity.md`.

### Out of scope

Every "keep refused" and "out of scope" row of the PRD.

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
- **Numbered `gh pr edit`.** In `ghReason`: `pr edit` accepts one all-digit target only
  when the flags are exactly one `--body-file` / `-F`. The file check is unchanged. Without
  a number, behaviour is unchanged. Update the refusal message.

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
```

Never added: `Bash(git *)`, `Bash(git branch *)`, `Bash(git worktree *)`, `Bash(gh *)`,
`Bash(gh api *)`, `Bash(gh pr edit *)`.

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
```

## Tasks

- [ ] Post the coordination comment on #534 (orchestrator or maintainer)
- [ ] Guard tests: add the two tables above (red), including the two audit cases of the card
- [ ] Guard: read forms for `git grep|branch|ls-remote|worktree list`, `ls-tree` on the
      fast path, refusal of every other form
- [ ] Guard: pure-reader lines allowed before the text rules
- [ ] Guard: numbered `gh pr edit` with `--body-file` only; flip the two
      `gh pr edit 305 --body-file` expectations in `test_agents.sh`, its message check and
      the matching rows of `guard_cases.jsonl`
- [ ] Templates: add the rules to both copies; settings test asserts each rule is present
      and each "never added" rule is absent
- [ ] R6: reproduce, then rule + guard refusal, or document
- [ ] Prompts: `cdamux/prompts/worker-preamble.md` and
      `skills/core/cda-dev/prompts/worker.md`: `gh pr create --head <your spawn branch>
      --title "…" --body-file <file>`, and `gh pr edit <n> --body-file <file>`
- [ ] ADR-019 amendment: audit result, read forms, pure-reader order (amends 2026-12-01),
      `ls-remote` (amends 2026-12-10), numbered `pr edit` and its residual risk
- [ ] Docs listed in scope

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A flag of a "read" command runs a program | Closed flag lists; tests for abbreviations and short clusters |
| A text rule is wider than the read form | The guard refuses every unmodeled form of the same subcommand |
| The pure-reader shortcut lets a push through | Literal lines only, every command in a fixed set; mixed lines keep today's rules |
| `Bash(grep *)` reads secrets | Guard path refusal, tested |
| A worker rewrites another PR's body | Accepted by the maintainer; recorded in the ADR |

## Test plan

Seams: the guard's exit code for a command line in a temp repo, and the rendered settings.

- [ ] Allowed and refused tables
- [ ] All existing guard cases still pass, except the two flipped `pr edit` expectations
- [ ] Settings templates identical, new rules present, broad rules absent
- [ ] Live check (maintainer or orchestrator): a fresh worker runs the allowed table with
      no denial, `gh pr edit` excluded unless a scratch PR exists

## Verification

- [ ] `cargo test --workspace` (cdamux)
- [ ] `bash scripts/verify.sh`
